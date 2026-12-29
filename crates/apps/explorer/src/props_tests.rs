//! The Properties sheet's model: the rows a file and a folder get, their
//! geometry, what Apply writes, and the writes on a temporary folder.

use super::*;
use crate::dialogs::Dialog;
use crate::place::Place;
use crate::props_picture::PICTURE_BROWSE;
use crate::tests::folder_window;
use repriseapp::{MAIN, PointerInput};
use reprisebus::mutex::lock;
use reprisebus::testsession::TestDir as _;
use reprisefs::props::Inside;
use reprisefs::udisks::{Disk, Snapshot, Volume};
use reprisekit::controls::filesheet::{
    ALLOW_GROUP, ALLOW_INSIDE, ALLOW_OTHERS, ATTR_ONLY, ATTR_TREE, CHANGE_ICON, CHANGE_ICON_OK,
    CHANGE_ICON_RESTORE, FIND_TARGET, HIDDEN, NAME, READ_ONLY, SHORTCUT_IDS, SUMMARY_IDS,
    attr_labels,
};
use reprisekit::controls::form::{Control, Item};
use reprisekit::controls::propsheet::Event as Sheet;
use reprisekit::controls::{form, propsheet};
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::{TextEdit, keysym};
use reprisekit::theme::{FontConfig, Theme};
use std::os::unix::fs::{MetadataExt, PermissionsExt};

const FOLDER: reprisekit::controls::filesheet::Subject =
    reprisekit::controls::filesheet::Subject::Folder;
const RO_TRUE: reprisefs::props::AttrMoves = reprisefs::props::AttrMoves {
    read_only: Some(true),
    backup: None,
    index: None,
    executable: None,
    allow: None,
};
const RO_FALSE: reprisefs::props::AttrMoves = reprisefs::props::AttrMoves {
    read_only: Some(false),
    backup: None,
    index: None,
    executable: None,
    allow: None,
};

fn read_only() -> Moves {
    Moves { attrs: RO_TRUE, ..Moves::default() }
}

fn text() -> TextRenderer {
    TextRenderer::load(&FontConfig::default())
}

fn px() -> u32 {
    Theme::default().fonts.size_px
}

fn info(is_dir: bool) -> FileInfo {
    FileInfo {
        name: "New Text Document".into(),
        labelled: false,
        hidden_ext: ".zip".into(),
        path: PathBuf::from("/home/user/Desktop/New Text Document.zip"),
        is_dir,
        links_folder: false,
        type_name: if is_dir { "File Folder".into() } else { "Compressed (zipped) Folder".into() },
        opens_with: (!is_dir).then(|| "Compressed (zipped) Folders".to_string()),
        opens_with_icon: None,
        location: "/home/user/Desktop".into(),
        size: 140,
        on_disk: 4096,
        contains: is_dir.then_some((0, 1)),
        partial: false,
        denied: false,
        created: Some(1_757_000_000),
        modified: Some(1_757_000_000),
        accessed: Some(1_757_000_000),
        read_only: false,
        executable: false,
        can_set_executable: !is_dir,
        fixed: Default::default(),
        hidden: false,
        listed: false,
        is_shortcut: false,
        broken_link: false,
        robots: None,
        summary: None,
        own_icon: None,
        own_picture: None,
        launcher: None,
        description: None,
        rights: None,
        taken: None,
        camera: None,
    }
}

/// The page's captions from the top down, `---` for a separator.
fn labels(info: &FileInfo) -> Vec<String> {
    let (page, _) = general_page(&facts(info, true), "", None, None);
    let caption = |it: &Item| match &it.control {
        Control::Label { text, .. } if it.id.starts_with("l_") => Some(text.clone()),
        _ => it.id.starts_with("sep").then(|| "---".into()),
    };
    page.items.iter().filter_map(caption).collect()
}

#[test]
fn a_files_rows_run_from_header_to_attributes() {
    assert_eq!(
        labels(&info(false)),
        [
            "---",
            "Type of file:",
            "Opens with:",
            "---",
            "Location:",
            "Size:",
            "Size on disk:",
            "---",
            "Created:",
            "Modified:",
            "Accessed:",
            "---",
            "Attributes:",
        ]
    );
}

#[test]
fn a_file_without_times_leaves_modified_and_accessed_blank() {
    let mut i = info(false);
    (i.modified, i.accessed) = (None, None);
    let f = facts(&i, true);
    assert_eq!((f.modified.as_str(), f.accessed.as_str()), ("", ""));
    assert!(!facts(&info(false), true).modified.is_empty());
}

#[test]
fn a_folders_rows_drop_the_program_and_the_two_other_times() {
    assert_eq!(
        labels(&info(true)),
        [
            "---",
            "Type:",
            "Location:",
            "Size:",
            "Size on disk:",
            "Contains:",
            "---",
            "Created:",
            "---",
            "Attributes:",
        ]
    );
    assert_eq!(facts(&info(true), true).contains.as_deref(), Some("0 Files, 1 Folder"));
}

#[test]
fn a_folder_that_may_not_be_opened_has_no_size_and_says_access_is_denied() {
    let mut i = info(true);
    i.add_totals(reprisefs::props::FolderTotals { denied: true, ..Default::default() });
    let f = facts(&i, true);
    assert_eq!((f.size.as_str(), f.on_disk.as_str()), ("Not known", "Not known"));
    assert_eq!(f.contains.as_deref(), Some("Access is denied"));
}

#[test]
fn size_on_disk_reads_like_size() {
    // Size on disk is the blocks the file takes.
    let f = facts(&info(false), true);
    assert_eq!((f.size.as_str(), f.on_disk.as_str()), ("140 bytes", "4.00 KB (4,096 bytes)"));
}

#[test]
fn a_folder_counted_part_way_reads_at_least() {
    let mut f = info(true);
    f.contains = Some((49_999, 1));
    f.partial = true;
    let f = facts(&f, true);
    assert_eq!(f.contains.as_deref(), Some("At least 49,999 Files, 1 Folder"));
    assert_eq!(f.size, "At least 140 bytes");
}

#[test]
fn no_birth_time_drops_the_created_row() {
    let mut f = info(false);
    f.created = None;
    assert!(!labels(&f).contains(&"Created:".to_string()));
}

fn props(info: FileInfo) -> Props {
    let name = info.name.clone();
    let (page, height) = general_page(&facts(&info, true), &name, None, None);
    let sheet = PropSheet::new(&["General"], vec![page], (SHEET_W, height));
    Props { caption: name.clone(), opened_name: name, ..Props::of(info, sheet) }
}

#[test]
fn a_places_own_sheet_is_titled_by_its_shell_name_or_refused() {
    // The field keeps the real directory's name, so OK can't rename `$HOME` to a label.
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = crate::tests::test_ctx();
    let here = Place::Folder(dir.path().join("Reports"));
    std::fs::create_dir(dir.path().join("Reports")).expect("mkdir");
    let mut ex = crate::tests::test_explorer(here.clone(), &mut ctx);

    let (path, name, caption) = ex.place_sheet().expect("a folder has its own sheet");
    assert_eq!(path, dir.path().join("Reports"));
    assert_eq!((name.as_str(), caption.as_str()), ("Reports", "Reports"));

    for (place, caption) in [
        (Place::Documents, "Documents".to_string()),
        (Place::Home, reprisefs::places::home_label()),
        (Place::Desktop, "Desktop".to_string()),
    ] {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("HOME"));
        ex.place = place.clone();
        let (path, name, title) = ex.place_sheet().expect("a shell folder has a sheet");
        assert_eq!(path, place.path().expect("its directory"));
        assert_eq!(title, caption, "the caption is its shell name");
        let real = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        assert_eq!(name, real, "the field keeps the real directory name");
        assert!(path.starts_with(&home));
    }
    // Home: its field holds the real directory name, so OK cannot rename `$HOME` to the label.
    ex.place = Place::Home;
    let (_, name, caption) = ex.place_sheet().expect("Home has a sheet");
    assert_ne!(name, caption);

    for place in [Place::Computer, Place::RecycleBin] {
        ex.place = place.clone();
        assert!(ex.place_sheet().is_none(), "{place:?} has no folder sheet");
    }
    ex.place = Place::Computer;
    assert_eq!(ex.properties(&mut ctx), repriseapp::Reply::none());
    assert!(ex.props.is_none());
}

fn row_value(ex: &crate::Explorer, id: &str) -> String {
    match ex.props.as_ref().and_then(|p| p.sheet.open().item(id)).map(|i| &i.control) {
        Some(Control::Label { text, .. }) => text.clone(),
        _ => String::new(),
    }
}

#[test]
fn a_sheet_goes_up_with_numbers_and_the_names_take_their_places() {
    use reprisefs::rights::{Account, name_within};
    let dir = tempfile::tempdir().expect("a temp dir");
    let paths = ["a.txt", "b.txt"].map(|n| dir.path().join(n));
    for (path, mode) in paths.iter().zip([0o640, 0o600]) {
        std::fs::write(path, "hello").expect("write");
        std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).expect("chmod");
    }
    let meta = std::fs::metadata(&paths[0]).expect("the file's owner");
    let named = |account, id: u32| {
        let long = std::time::Duration::from_secs(60);
        let name = name_within(account, long, &std::sync::atomic::AtomicBool::new(false));
        name.map_or_else(|| id.to_string(), |(name, _)| name)
    };
    let user = named(Account::User(meta.uid()), meta.uid());
    let group = named(Account::Group(meta.gid()), meta.gid());
    let mut ctx = crate::tests::test_ctx();
    let place = crate::place::Place::Folder(dir.path().to_path_buf());
    let mut ex = crate::tests::test_explorer(place, &mut ctx);

    ex.open_properties(&paths[0], "a.txt", "a.txt", &mut ctx);
    assert_eq!(row_value(&ex, "v_owner"), format!("{} (you)", meta.uid()));
    let line = |group: &str| format!("Group {group}:");
    assert_eq!(row_value(&ex, "v_right1"), line(&meta.gid().to_string()));
    let size = ex.props.as_ref().map(|p| p.size());
    ex.finish_puts(&mut ctx);
    assert_eq!(row_value(&ex, "v_owner"), format!("{user} (you)"));
    assert_eq!(row_value(&ex, "v_right0"), "Owner: open and change");
    assert_eq!(row_value(&ex, "v_right1"), line(&group));
    assert_eq!(row_value(&ex, "v_right2"), "Everyone else:");
    assert_eq!(ex.props.as_ref().map(|p| p.size()), size);

    ex.read_sheet_again(&paths[0], &mut ctx);
    assert_eq!(row_value(&ex, "v_owner"), format!("{user} (you)"), "kept");
    assert_eq!(row_value(&ex, "v_right1"), line(&group), "kept");
    ex.close_props(&mut ctx);

    ex.sv.selection.set.extend([0, 1]);
    ex.properties(&mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(row_value(&ex, "v_owner"), format!("{user} (you)"));
    assert_eq!(row_value(&ex, "v_right0"), "Differs between the items");
    assert_eq!(row_value(&ex, "v_right1"), line(&group));
}

#[test]
fn a_shares_own_sheet_holds_its_name_and_takes_no_other() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let share = dir.folder("gvfs/sftp:host=nas,port=2222,user=ann");
    let (mut ctx, mut ex) = folder_window(&share);
    ex.properties(&mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_ref().expect("the sheet");
    assert_eq!(filesheet::typed_name(p.general()), "ann on nas");
    let name = p.general().item(NAME).map(|i| &i.control);
    assert!(matches!(name, Some(Control::Edit { enabled: false, .. })), "{name:?}");
    assert_eq!(p.new_name(), Ok(None));
}

#[test]
fn a_folders_totals_arrive_after_the_sheet_opens() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("sub");
    sub.file("inner/a.txt", "hello");
    let (mut ctx, mut ex) = folder_window(dir.path());

    ex.open_properties(&sub, "sub", "sub", &mut ctx);
    let size = ex.props.as_ref().expect("the sheet").size();
    for id in ["v_size", "v_disk", "v_has"] {
        assert_eq!(row_value(&ex, id), filesheet::calculating(), "{id} before the walk");
    }

    let renamed = dir.path().join("renamed meanwhile");
    std::fs::rename(&sub, &renamed).expect("rename");
    _ = ex.follow_rename(&sub, &renamed, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(row_value(&ex, "v_has"), format_contains(1, 1, false));
    assert_eq!(row_value(&ex, "v_size"), format_size(5));
    assert_eq!(ex.props.as_ref().map(|p| p.size()), Some(size));
    assert_eq!(ex.props.as_ref().and_then(|p| p.info.contains), Some((1, 1)));
}

#[test]
fn the_tree_attribute_write_reaches_the_subfolders_and_closes_the_sheet() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.path().join("Reports");
    std::fs::create_dir_all(full.join("2026")).expect("mkdir");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&full, "Reports", "Reports", &mut ctx);
    ex.finish_puts(&mut ctx);

    let form = attr_form(&RO_TRUE, None, FOLDER);
    assert!(attr_tree_picked(&form));
    let a = AttrConfirm { set: None, moves: read_only(), close: true, form };
    ex.attrs_confirmed(a, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none());
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode();
    assert_eq!(mode(&full.join("2026")) & 0o222, 0);
    for p in [full.join("2026"), full.clone()] {
        std::fs::set_permissions(&p, PermissionsExt::from_mode(0o755)).expect("chmod back");
    }
}

#[test]
fn a_folders_hidden_asks_first_and_lists_its_tree() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.path().join("Reports");
    std::fs::create_dir_all(full.join("sub")).expect("mkdir");
    std::fs::create_dir_all(full.join(".git")).expect("mkdir");
    full.file("a.txt", "a");
    std::fs::write(full.join(".git").join("HEAD"), "ref").expect("write");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let tick = |ex: &mut crate::Explorer, on: bool, ctx: &mut repriseapp::Ctx| {
        let p = ex.props.as_mut().expect("the sheet");
        p.sheet.open_mut().set_check(HIDDEN, on);
        ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, ctx);
    };
    let label = |ex: &crate::Explorer| match ex.dialog() {
        Some(crate::dialogs::Dialog::AttrConfirm(a)) => match a.form.item("attr_verb") {
            Some(Item { control: Control::Label { text, .. }, .. }) => text.clone(),
            _ => String::new(),
        },
        _ => panic!("Confirm Attribute Changes is up"),
    };
    ex.open_properties(&full, "Reports", "Reports", &mut ctx);
    ex.finish_puts(&mut ctx);
    tick(&mut ex, true, &mut ctx);
    assert_eq!(label(&ex), "hide");
    assert!(full.exists(), "nothing is written before the answer");
    ex.dialog_event(repriseapp::Event::CloseRequest, &mut ctx);
    assert!(ex.dialog().is_none());
    assert!(filesheet::hidden(ex.props.as_ref().unwrap().sheet.open()));

    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    let Some(crate::dialogs::Dialog::AttrConfirm(a)) = ex.take_up() else {
        panic!("Confirm Attribute Changes is up");
    };
    assert!(attr_tree_picked(&a.form));
    ex.attrs_confirmed(a, &mut ctx);
    ex.finish_puts(&mut ctx);
    let hidden = dir.path().join(".Reports");
    let list = |d: &Path| std::fs::read_to_string(d.join(".hidden")).ok();
    assert_eq!(list(&hidden).as_deref(), Some("a.txt\nsub\n"));
    assert_eq!(list(&hidden.join(".git")), None);

    ex.open_properties(&hidden, ".Reports", ".Reports", &mut ctx);
    ex.finish_puts(&mut ctx);
    tick(&mut ex, false, &mut ctx);
    assert_eq!(label(&ex), "unhide");
    let a = ex.take_up().map(|d| match d {
        crate::dialogs::Dialog::AttrConfirm(a) => a,
        _ => unreachable!(),
    });
    ex.attrs_confirmed(a.unwrap(), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(list(&full), None);
    assert!(full.join(".git").join("HEAD").exists(), "the dotfile keeps its name");
}

/// Presses `press` on the sheet up and picks everything inside in the question it brings.
fn send_inside(ex: &mut crate::Explorer, press: propsheet::Event, ctx: &mut repriseapp::Ctx) {
    ex.props_outcome(press, ctx);
    let Some(Dialog::AttrConfirm(a)) = ex.take_up() else {
        panic!("Confirm Attribute Changes is up");
    };
    assert!(attr_tree_picked(&a.form));
    ex.attrs_confirmed(a, ctx);
}

#[test]
fn read_only_and_hidden_land_together_down_a_tree() {
    // The `.hidden` lists go in before the folders lose their write bits.
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.path().join("Reports");
    std::fs::create_dir_all(full.join("sub")).expect("mkdir");
    std::fs::write(full.join("sub").join("a.txt"), "a").expect("write");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let confirm = |ex: &mut crate::Explorer, ctx: &mut repriseapp::Ctx| {
        send_inside(ex, propsheet::Event::Apply, ctx);
        ex.finish_puts(ctx);
    };
    ex.open_properties(&full, "Reports", "Reports", &mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_mut().set_check(READ_ONLY, true);
    p.sheet.open_mut().set_check(HIDDEN, true);
    confirm(&mut ex, &mut ctx);

    let hidden = dir.path().join(".Reports");
    let list = |d: &Path| std::fs::read_to_string(d.join(".hidden")).ok();
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode();
    let listed = (list(&hidden), list(&hidden.join("sub")));
    let locked = mode(&hidden.join("sub")) & 0o222;
    let first_box = ex.take_up();

    ex.open_properties(&hidden, ".Reports", ".Reports", &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.props.as_mut().expect("the sheet").sheet.open_mut().set_check(HIDDEN, false);
    confirm(&mut ex, &mut ctx);
    let second_box = ex.take_up();
    for p in [full.join("sub"), full.clone()] {
        std::fs::set_permissions(&p, PermissionsExt::from_mode(0o755)).expect("chmod back");
    }

    assert!(first_box.is_none(), "both writes land without an error box");
    assert_eq!(listed.0.as_deref(), Some("sub\n"));
    assert_eq!(listed.1.as_deref(), Some("a.txt\n"));
    assert_eq!(locked, 0, "the subfolder is read-only");
    match second_box {
        Some(crate::dialogs::Dialog::Message { title, text, .. }) => {
            assert_eq!(title, "Properties");
            assert!(
                text.starts_with("Cannot change Reports: "),
                "the box names the folder: {text}"
            );
        }
        _ => panic!("a failed list write opens the error box"),
    }
    let sheet = ex.props.as_ref().expect("the sheet stays open under the box");
    assert_eq!(sheet.info.path, full, "the sheet reads the folder again");
}

#[test]
fn the_sheets_rename_refuses_a_taken_name() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let notes = dir.file("notes.txt", "notes");
    dir.file("report.txt", "report");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&notes, "notes", "notes", &mut ctx);
    if let Some(Item { control: Control::Edit { edit, .. }, .. }) =
        ex.props.as_mut().expect("the sheet").sheet.open_mut().item_mut(NAME)
    {
        *edit = TextEdit::new("report", false);
    }
    ex.props_event(
        repriseapp::Event::Key(crate::tests::key_in(reprisekit::textedit::keysym::RETURN)),
        &mut ctx,
    );

    match ex.dialog() {
        Some(crate::dialogs::Dialog::Message { text, .. }) => {
            assert_eq!(*text, reprisefs::names::taken_text("notes.txt"));
        }
        _ => panic!("a refusal box is up"),
    }
    assert!(ex.props.is_some());
    assert_eq!(std::fs::read_to_string(&notes).ok().as_deref(), Some("notes"));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("report.txt")).ok().as_deref(),
        Some("report")
    );
}

#[test]
fn the_sheets_rename_keeps_a_files_type() {
    use reprisekit::controls::propsheet::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    let desk = dir.file("Desk 1.jpg", "desk");
    let mut ctx = crate::tests::test_ctx();
    // The sheet of a desktop file: the window behind it lists another place.
    let mut ex = crate::tests::test_explorer(Place::Computer, &mut ctx);
    ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse([
        "50:image/jpeg:*.jpg\n50:text/plain:*.txt\n",
    ]));
    let typed = |ex: &mut crate::Explorer, name: &str, press: Event, ctx: &mut repriseapp::Ctx| {
        let sheet = &mut ex.props.as_mut().expect("the sheet").sheet;
        *sheet.open_mut().edit_mut(NAME).unwrap() = TextEdit::new(name, false);
        ex.props_outcome(press, ctx);
        ex.finish_puts(ctx);
    };
    ex.open_properties(&desk, "Desk 1.jpg", "Desk 1.jpg", &mut ctx);
    typed(&mut ex, "Desk St. Ives", Event::Apply, &mut ctx);
    let kept = dir.path().join("Desk St. Ives.jpg");
    assert!(kept.is_file() && !desk.exists());
    let sheet = ex.props.as_ref().expect("Apply keeps the sheet");
    assert_eq!(sheet.name(), "Desk St. Ives.jpg");

    typed(&mut ex, "Desk.txt", Event::Ok, &mut ctx);
    match ex.dialog() {
        Some(crate::dialogs::Dialog::Message { text, .. }) => {
            let name = "Desk St. Ives.jpg";
            let refused = reprisefs::names::other_type_text(name, "Desk.txt", ".jpg");
            assert_eq!(*text, refused);
        }
        _ => panic!("a refusal box is up"),
    }
    assert!(kept.is_file() && ex.props.is_some());
}

#[test]
fn the_sheets_rename_keeps_the_type_of_a_file_it_hides_and_lets_a_folders_link_go_free() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let list = dir.file("list.txt", "list");
    let link = dir.path().join("node.js");
    std::os::unix::fs::symlink(dir.path(), &link).expect("symlink");
    let globs = reprisefs::apps::MimeDb::parse(["50:text/plain:*.txt\n50:text/javascript:*.js\n"]);
    let name = |path: &Path, typed: &str, hidden: bool| {
        let shown = path.file_name().expect("a name").to_string_lossy();
        let info = reprisefs::props::glance_in(path, &shown, &[], &globs, None).expect("read");
        let mut p = props(info);
        let general = p.general_mut();
        *general.edit_mut(NAME).unwrap() = TextEdit::new(typed, false);
        general.set_check(HIDDEN, hidden);
        p.name_to_write(&globs).map(|n| n.expect("a new name"))
    };
    assert_eq!(name(&list, "todo", true), Ok(".todo.txt".into()));
    assert_eq!(name(&list, "todo", false), Ok("todo.txt".into()));
    assert_eq!(name(&list, ".todo", false), Ok(".todo".into()));
    assert_eq!(name(&link, "node", false), Ok("node".into()));
}

#[test]
fn a_file_renamed_through_its_sheet_stays_selected() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), name).expect("write");
    }
    let mut ctx = crate::tests::test_ctx();
    let place = crate::place::Place::Folder(dir.path().to_path_buf());
    let mut ex = crate::tests::test_explorer(place, &mut ctx);
    ex.select_paths(&[dir.path().join("a.txt")]);
    ex.properties(&mut ctx);
    ex.finish_puts(&mut ctx);
    let sheet = &mut ex.props.as_mut().expect("the sheet").sheet;
    *sheet.open_mut().edit_mut(NAME).unwrap() = TextEdit::new("z.txt", false);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.selection_paths(), [dir.path().join("z.txt")]);
}

#[test]
fn the_shown_folder_renamed_through_its_sheet_keeps_its_place_in_the_history() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("Reports")).expect("mkdir");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.go(Place::Folder(dir.path().join("Reports")), &mut ctx);
    ex.properties(&mut ctx);
    ex.finish_puts(&mut ctx);
    if let Some(Item { control: Control::Edit { edit, .. }, .. }) =
        ex.props.as_mut().expect("the sheet").sheet.open_mut().item_mut(NAME)
    {
        *edit = TextEdit::new("Done", false);
    }
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    let done = Place::Folder(dir.path().join("Done"));
    assert_eq!(ex.place, done);
    ex.run(crate::commands::Command::Back, &mut ctx);
    ex.run(crate::commands::Command::Forward, &mut ctx);
    assert_eq!(ex.place, done);
}

#[test]
fn the_sheets_rename_relabels_a_folders_row_in_the_tree() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    let mut ctx = crate::tests::test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = crate::tests::test_explorer(here.clone(), &mut ctx);
    // `tempdir` names start with a dot, so the tree hides the chain until hidden entries are shown.
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(here.clone(), &mut ctx);
    let node = ex.tree_path_of(&here).expect("this folder's node");
    let labels = |ex: &crate::Explorer, path: &[usize]| -> Vec<String> {
        ex.tree
            .node(path)
            .map(|n| n.children.iter().map(|c| c.label.clone()).collect())
            .unwrap_or_default()
    };
    assert_eq!(labels(&ex, &node), ["sub"]);

    let i = ex.items.iter().position(|it| it.name == "sub").expect("sub");
    ex.sv.selection.set_only(Some(i));
    ex.properties(&mut ctx);
    assert_eq!(ex.props_child().map(|c| c.title), Some("sub Properties".to_string()));
    // Type the new name and press Enter, the sheet's OK.
    if let Some(Item { control: Control::Edit { edit, .. }, .. }) =
        ex.props.as_mut().expect("the sheet").sheet.open_mut().item_mut(NAME)
    {
        *edit = TextEdit::new("renamed", false);
    }
    ex.props_event(
        repriseapp::Event::Key(crate::tests::key_in(reprisekit::textedit::keysym::RETURN)),
        &mut ctx,
    );

    assert!(dir.path().join("renamed").is_dir());
    assert!(ex.props.is_none());
    let node = ex.tree_path_of(&here).expect("this folder's node");
    assert_eq!(labels(&ex, &node), ["renamed"]);
    let mut child = node.clone();
    child.push(0);
    assert_eq!(ex.place_of(&child), Some(Place::Folder(dir.path().join("renamed"))));
}

#[test]
fn apply_follows_the_name_and_the_read_only_box() {
    let mut p = props(info(false));
    assert!(!p.dirty());
    assert_eq!(p.name(), "New Text Document");
    let set_name = |p: &mut Props, s: &str| {
        if let Some(Item { control: Control::Edit { edit, .. }, .. }) =
            p.sheet.open_mut().item_mut(NAME)
        {
            *edit = TextEdit::new(s, false);
        }
    };
    set_name(&mut p, "Notes");
    assert!(p.dirty());
    set_name(&mut p, "New Text Document");
    assert!(!p.dirty());
    set_name(&mut p, "  ");
    assert!(!p.dirty(), "an empty name has nothing to write");
    set_name(&mut p, "New Text Document");

    if let Some(Item { control: Control::Check { checked, .. }, .. }) =
        p.sheet.open_mut().item_mut(READ_ONLY)
    {
        *checked = true;
    }
    assert!(p.dirty());
    assert_eq!(p.read_only(), Some(true));
    assert_eq!(p.caption, "New Text Document");
}

#[test]
fn executable_writes_only_when_it_moves() {
    use reprisekit::controls::filesheet::EXECUTABLE;
    let mut p = props(info(false));
    assert_eq!(p.executable(), None);
    p.sheet.open_mut().set_check(EXECUTABLE, true);
    assert_eq!(p.executable(), Some(true));
    assert_eq!(p.attrs().executable, Some(true));
    assert!(p.dirty());
    p.sheet.open_mut().set_check(EXECUTABLE, false);
    assert!(!p.dirty());
    let folder = props(info(true));
    assert!(matches!(
        folder.general().control(EXECUTABLE),
        Some(Control::Check { enabled: false, checked: false, .. })
    ));
}

#[test]
fn hidden_renames_and_an_indeterminate_box_writes_nothing() {
    let mut p = props(info(false));
    p.sheet.open_mut().set_check(HIDDEN, true);
    assert_eq!(p.new_name(), Ok(Some(".New Text Document.zip".into())));
    assert_eq!(p.hidden(), Some(true));
    assert!(p.dirty());

    // A file its folder's .hidden lists opens ticked and keeps its name; clearing the box writes Hidden alone.
    let mut listed = info(false);
    (listed.hidden, listed.listed) = (true, true);
    let mut p = props(listed);
    assert!(filesheet::hidden(p.sheet.open()));
    assert!(!p.dirty());
    p.sheet.open_mut().set_check(HIDDEN, false);
    assert_eq!((p.new_name(), p.hidden()), (Ok(None), Some(false)));
    assert!(p.dirty());

    let mut p = props(info(true));
    assert_eq!(p.read_only(), None);
    assert!(!p.dirty());
    p.sheet.open_mut().set_check(READ_ONLY, false);
    assert_eq!(p.read_only(), Some(false), "off is a change from indeterminate");
}

#[test]
fn the_attribute_question_names_the_change_and_the_scope() {
    let f = attr_form(&RO_TRUE, None, FOLDER);
    let label_of = |id: &str| match f.control(id) {
        Some(Control::Label { text, .. }) => text.clone(),
        Some(Control::Radio { label, .. }) => label.clone(),
        _ => String::new(),
    };
    assert_eq!(label_of("attr_intro"), "You have chosen to make the following attribute changes:");
    assert_eq!(label_of("attr_verb"), "set read-only");
    assert_eq!(label_of(ATTR_TREE), attr_labels()[1]);
    assert_eq!(label_of(ATTR_ONLY), attr_labels()[0]);
    assert!(attr_tree_picked(&f), "opens on the tree radio");
    assert_eq!(
        attr_form(&RO_FALSE, None, FOLDER)
            .item("attr_verb")
            .map(|i| match &i.control {
                Control::Label { text, .. } => text.clone(),
                _ => String::new(),
            })
            .as_deref(),
        Some("unset read-only")
    );
    assert_eq!(f.default_button().map(|i| f.items[i].id), Some(ATTR_OK));
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_the_sheets() {
    // Writes `target/props-file.png` and `target/props-folder.png` for a visual check.
    let theme = Theme { access_keys: true, ..Theme::default() };
    let t = text();
    for (dir, out) in [(false, "props-file.png"), (true, "props-folder.png")] {
        let mut info = info(dir);
        info.name = if dir { "New Folder".into() } else { info.name };
        let mut p = props(info);
        p.sheet.set_apply_enabled(false);
        let (w, h) = p.sheet.size;
        let mut c = Canvas::new(w as u32, h as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        reprisekit::controls::propsheet::draw(&mut c, &t, &theme.paint(), &p.sheet, px());
        reprisekit::raster::write_preview(&c, out);
    }
}

#[test]
fn read_only_on_an_empty_folder_is_written_without_a_question() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let empty = dir.folder("Empty");
    let mut ctx = crate::tests::test_ctx();
    let here = crate::place::Place::Folder(dir.path().to_path_buf());
    let mut ex = crate::tests::test_explorer(here, &mut ctx);
    ex.open_properties(&empty, "Empty", "Empty", &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.props.as_mut().expect("the sheet").sheet.open_mut().set_check(READ_ONLY, true);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(std::fs::metadata(&empty).expect("stat").permissions().readonly());
}

#[test]
fn change_opens_the_chooser_with_always_checked_and_greyed() {
    // Change... only writes the file type's default.
    use reprisekit::controls::openwith;
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.file("notes.txt", "notes");
    let (mut ctx, mut ex) = folder_window(dir.path());
    sheet_up(&mut ex, &path, &mut ctx);
    let sheet = ex.props.as_ref().map(|p| p.id);
    ex.choose_program_for(&path, sheet, &mut ctx);
    assert_eq!(ex.parent_of(ex.dialog_win()), PROPS);
    match ex.dialogs.up_mut() {
        Some(Dialog::ChooseProgram(c)) => {
            assert_eq!(c.ow.always, openwith::Check { on: true, enabled: false });
            assert_eq!(c.sheet, sheet);
            assert_eq!(
                c.ow.key(reprisekit::controls::form::Key::Access('b')),
                openwith::Event::Browse,
                "Browse... stays live"
            );
        }
        other => panic!("expected the chooser, got {:?}", other.is_some()),
    }
}

#[test]
fn a_blue_attribute_box_picks_a_radio_by_its_label_16_px_in() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = crate::tests::test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    let mut ex =
        crate::tests::test_explorer(crate::Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let form = attr_form(&RO_TRUE, None, FOLDER);
    let only = form.item(ATTR_ONLY).expect("the this-folder radio").rect;
    ex.raise(crate::dialogs::Dialog::AttrConfirm(AttrConfirm {
        set: None,
        moves: read_only(),
        close: false,
        form,
    }));
    let mut c = Canvas::new(ATTR_SIZE.0 as u32, ATTR_SIZE.1 as u32);
    ex.draw_dialog(&mut c, &ctx);
    ex.dialog_event(crate::tests::press_at(only.x + 16, only.y + 5, 0), &mut ctx);
    ex.dialog_event(crate::tests::release_at(only.x + 16, only.y + 5), &mut ctx);
    let Some(crate::dialogs::Dialog::AttrConfirm(a)) = ex.dialog() else {
        panic!("the box stays up");
    };
    assert!(!attr_tree_picked(&a.form), "the click picks the this-folder radio");
}

#[test]
fn the_attribute_box_is_left_unlit_after_press_release_and_leave() {
    use reprisekit::controls::form::Light;
    use reprisekit::pointer::Interaction;
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = crate::tests::test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    let mut ex =
        crate::tests::test_explorer(crate::Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let form = attr_form(&RO_TRUE, None, FOLDER);
    let only = form.index_of(ATTR_ONLY).expect("the this-folder radio");
    let cancel = form.index_of(ATTR_CANCEL).expect("Cancel");
    let (r, cr) = (form.items[only].rect, form.items[cancel].rect);
    ex.raise(crate::dialogs::Dialog::AttrConfirm(AttrConfirm {
        set: None,
        moves: read_only(),
        close: false,
        form,
    }));
    let mut c = Canvas::new(ATTR_SIZE.0 as u32, ATTR_SIZE.1 as u32);
    ex.draw_dialog(&mut c, &ctx);
    let form = |ex: &crate::Explorer| match ex.dialog() {
        Some(crate::dialogs::Dialog::AttrConfirm(a)) => a.form.clone(),
        _ => panic!("the box stays up"),
    };
    use repriseapp::Event;
    let (x, y) = (r.x + 16, r.y + 5);
    let press = |x, y| crate::tests::press_at(x, y, 0);
    let release = |x, y| crate::tests::release_at(x, y);
    assert!(ex.dialog_event(Event::Pointer(PointerInput::Motion { x, y }), &mut ctx).redraw);
    assert_eq!(form(&ex).lit(only, Light::Body), Interaction::Hot);
    ex.dialog_event(press(x, y), &mut ctx);
    ex.dialog_event(release(x, y), &mut ctx);
    assert!(ex.dialog_event(Event::Pointer(PointerInput::Leave), &mut ctx).redraw);
    assert_eq!(form(&ex).lit(only, Light::Body), Interaction::Idle);
    ex.dialog_event(press(cr.x + 5, cr.y + 5), &mut ctx);
    assert_eq!(form(&ex).lit(cancel, Light::Body), Interaction::Pressed);
    ex.dialog_event(Event::Pointer(PointerInput::Motion { x: 2, y: 2 }), &mut ctx);
    assert_eq!(form(&ex).lit(cancel, Light::Body), Interaction::Idle);
    ex.dialog_event(release(2, 2), &mut ctx);
    assert!(!form(&ex).holding());
}

#[test]
fn a_several_item_caption_cuts_a_long_first_name() {
    use crate::props_host::set_caption;
    assert_eq!(set_caption("a.txt"), "a.txt, ...");
    assert_eq!(set_caption("twenty-four chars, exact"), "twenty-four chars, exact, ...");
    assert_eq!(
        set_caption("a rather long file name for wrapping tests.txt"),
        "a rather long file na..., ..."
    );
    assert_eq!(
        set_caption("a rather long file ne\u{301}w name.txt"),
        "a rather long file ne\u{301}..., ...",
        "the accent stays on its letter"
    );
}

#[test]
fn properties_over_a_multi_selection_opens_the_combined_sheet() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("a.txt", "aa");
    dir.file("b.txt", "bbb");
    dir.file("sub/c.txt", "c");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let at = |ex: &crate::Explorer, name: &str| {
        ex.items.iter().position(|i| i.path.file_name().is_some_and(|n| n == name)).expect(name)
    };
    let (a, b, sub) = (at(&ex, "a.txt"), at(&ex, "b.txt"), at(&ex, "sub"));
    ex.sv.selection.set = [a, b, sub].into_iter().collect();
    ex.sv.selection.focus = Some(b);

    ex.properties(&mut ctx);
    let p = ex.props.as_ref().expect("the combined sheet");
    let first = ex.items[b].name.clone();
    assert_eq!(ex.props_child().expect("the sheet").title, format!("{first}, ... Properties"));
    assert_eq!(p.info.path, dir.path().join("b.txt"), "the focused one leads");
    assert_eq!(row_value(&ex, "v_type"), "Multiple Types");
    assert_eq!(row_value(&ex, filesheet::COUNT), filesheet::calculating());
    ex.finish_puts(&mut ctx);
    assert_eq!(row_value(&ex, filesheet::COUNT), format_contains(3, 1, false));

    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_mut().set_check_state(READ_ONLY, CheckState::On);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    let Some(crate::dialogs::Dialog::AttrConfirm(a)) = ex.take_up() else {
        panic!("a folder with something in it asks first");
    };
    assert_eq!(a.set.as_ref().map(Vec::len), Some(3));
    ex.attrs_confirmed(a, &mut ctx);
    ex.finish_puts(&mut ctx);
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode();
    assert_eq!(mode(&dir.path().join("sub/c.txt")) & 0o222, 0, "down the tree");
    let p = ex.props.as_ref().expect("Apply keeps the sheet");
    assert_eq!(p.set.as_ref().and_then(|s| s.read_only), Some(true));
    assert!(!p.dirty(), "the sheet shows what was written");
    for f in ["a.txt", "b.txt", "sub/c.txt", "sub"] {
        let path = dir.path().join(f);
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).expect("chmod back");
    }
}

#[test]
fn hidden_over_a_set_renames_each_item() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("a.txt", "a");
    dir.file("b.txt", "b");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.folders.show_hidden = true;
    let n = ex.items.len();
    ex.sv.selection.select_all(n);
    ex.properties(&mut ctx);
    let p = ex.props.as_mut().expect("the combined sheet");
    p.sheet.open_mut().set_check_state(HIDDEN, CheckState::On);
    assert!(p.dirty());
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none());
    for f in [".a.txt", ".b.txt"] {
        assert!(dir.path().join(f).exists(), "{f}");
    }
    assert_eq!(ex.sv.selection.len(), n);
    ex.reverse_last(false, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(["a.txt", "b.txt"].iter().all(|f| dir.path().join(f).exists()));
}

#[test]
fn folder_and_shortcut_set_sheets_get_their_tabs() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    dir.file("a.txt", "a");
    let app = "[Desktop Entry]\nType=Application\nName=App\nExec=app\n";
    reprisefs::apps::write_launcher(&dir.path().join("app.desktop"), app).expect("write");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&dir.path().join("sub"), "sub", "sub", &mut ctx);
    let labels =
        |ex: &crate::Explorer| ex.props.as_ref().expect("a sheet").sheet.tabs.labels.clone();
    assert_eq!(labels(&ex), ["General", "Sharing", "Customize"]);

    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_tab(1);
    p.general_mut().set_check(HIDDEN, true);
    assert!(p.dirty(), "Hidden on General moved with Sharing open");

    ex.props = None;
    let n = ex.items.len();
    ex.sv.selection.set = (0..n).filter(|&i| ex.items[i].path.extension().is_some()).collect();
    ex.properties(&mut ctx);
    assert_eq!(labels(&ex), ["General", "Compatibility", "Summary"]);
}

#[test]
fn advanced_attributes_hands_the_archive_box_to_apply() {
    use reprisekit::controls::filesheet::{ADV_ARCHIVE, ADVANCED, robots_chosen};
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.file("a.txt", "a");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    ex.props_outcome(
        reprisekit::controls::propsheet::Event::Page(
            0,
            reprisekit::controls::form::Event::Pressed(ADVANCED),
        ),
        &mut ctx,
    );
    let Some(crate::dialogs::Dialog::Advanced { form, live, .. }) = ex.dialogs.up_mut() else {
        panic!("Advanced Attributes is up");
    };
    assert!(*live);
    assert_eq!(robots_chosen(form), [CheckState::On, CheckState::On]);
    form.focus_id(ADV_ARCHIVE);
    form.key(reprisekit::controls::form::Key::Space);
    let Some(crate::dialogs::Dialog::Advanced { form, .. }) = ex.take_up() else { unreachable!() };
    ex.advanced_chosen(&form);
    assert!(ex.props.as_ref().is_some_and(|p| p.dirty()));
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(reprisefs::meta::robots(&f, reprisefs::meta::BACKUP), Some(false));
    assert!(!ex.props.as_ref().is_some_and(|p| p.dirty()));
}

#[test]
fn a_files_summary_writes_its_fields() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.file("a.txt", "a");
    reprisefs::meta::set_summary(&f, reprisefs::meta::AUTHOR, "Ann").expect("xattr");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    assert_eq!(p.sheet.tabs.labels, ["General", "Summary", "Checksums"]);
    p.sheet.open_tab(1);
    let page = p.sheet.open_mut();
    assert!(matches!(
        page.control(SUMMARY_IDS[2]),
        Some(Control::Edit { edit, .. }) if edit.text() == "Ann"
    ));
    page.focus_id(SUMMARY_IDS[0]);
    type_into(page, "Q");
    assert!(p.dirty());
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(
        reprisefs::meta::get(&f, reprisefs::meta::TITLE).expect("read"),
        Some("Q".to_string())
    );
    assert!(!ex.props.as_ref().is_some_and(|p| p.dirty()));
}

#[test]
fn a_summary_the_file_refuses_keeps_the_sheet_and_says_so() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.file("a.txt", "a");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_tab(1);
    let page = p.sheet.open_mut();
    page.focus_id(SUMMARY_IDS[0]);
    type_into(page, "Q");
    // A file of one's own that is only read-only takes the write: its folder has to refuse it.
    let mode = |m| std::fs::set_permissions(dir.path(), PermissionsExt::from_mode(m));
    mode(0o000).expect("chmod");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    mode(0o755).expect("chmod");
    assert!(
        matches!(ex.dialog(), Some(crate::dialogs::Dialog::Message { text, .. }) if text.starts_with("Cannot change a.txt"))
    );
    assert!(ex.props.is_some());
}

#[test]
fn the_sheets_fields_take_the_clipboard() {
    use reprisekit::textedit::EditKey;
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.file("a.txt", "a");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_tab(1);
    p.sheet.open_mut().focus_id(SUMMARY_IDS[5]);
    let ctrl = |sym: u32| {
        repriseapp::Event::Key(repriseapp::KeyInput::pressed(sym, None, repriseapp::Mods::CTRL))
    };
    let comments = |ex: &crate::Explorer| {
        ex.props.as_ref().and_then(|p| p.sheet.open().focused_edit()).and_then(|e| e.copy_text())
    };
    let clip = |ex: &mut crate::Explorer, ctx: &mut repriseapp::Ctx, sym: u32| {
        ex.props_event(ctrl(sym), ctx);
        repriseapp::keys::take_clipboard_for_tests()
    };
    assert!(clip(&mut ex, &mut ctx, u32::from(b'v')).paste);
    ex.props_event(repriseapp::Event::Pasted("one\ntwo".into()), &mut ctx);
    assert!(ex.props.as_ref().is_some_and(|p| p.dirty()));
    assert_eq!(comments(&ex).as_deref(), Some(""), "nothing selected");
    ex.props
        .as_mut()
        .expect("the sheet")
        .sheet
        .open_mut()
        .key(reprisekit::controls::form::Key::Edit(EditKey::SelectAll));
    let copy = clip(&mut ex, &mut ctx, u32::from(b'c')).copy;
    assert_eq!(copy.as_deref(), Some("one\ntwo"));
    let cut = clip(&mut ex, &mut ctx, u32::from(b'x')).copy;
    assert_eq!(cut.as_deref(), Some("one\ntwo"));
    assert_eq!(comments(&ex).as_deref(), Some(""));
    let left = clip(&mut ex, &mut ctx, keysym::HOME).copy;
    assert_eq!(left, None, "no clipboard for another key");
}

#[test]
fn a_late_paste_lands_in_the_name_field_its_ctrl_v_was_pressed_in_after_a_tab() {
    fn sheet(ex: &crate::Explorer) -> &reprisekit::controls::propsheet::PropSheet {
        &ex.props.as_ref().expect("the sheet").sheet
    }
    use reprisekit::controls::filesheet::NAME;
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.file("a.txt", "a");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    assert!(p.sheet.focus_control(NAME));
    let key = |sym: u32, ctrl: bool| {
        repriseapp::Event::Key(repriseapp::KeyInput::pressed(
            sym,
            None,
            repriseapp::Mods { ctrl, ..Default::default() },
        ))
    };
    ex.props_event(key(u32::from(b'v'), true), &mut ctx);
    assert!(repriseapp::keys::take_clipboard_for_tests().paste);
    ex.props_event(key(keysym::TAB, false), &mut ctx);
    let tabbed = sheet(&ex).open().focus();
    assert_ne!(tabbed, sheet(&ex).open().index_of(NAME));
    ex.props_event(repriseapp::Event::Pasted("XPASTE".into()), &mut ctx);
    assert_eq!(sheet(&ex).pages[0].edit_text(NAME), "XPASTE");
    assert_eq!(sheet(&ex).open().focus(), tabbed);
}

#[test]
fn change_icon_gives_a_folder_its_own_icon() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.folder("sub");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&sub, "sub", "sub", &mut ctx);
    ex.finish_puts(&mut ctx);
    let page = |ev| reprisekit::controls::propsheet::Event::Page(2, ev);
    ex.props_outcome(page(form::Event::Pressed(CHANGE_ICON)), &mut ctx);
    let Some(crate::dialogs::Dialog::ChangeIcon { form, name, .. }) = ex.dialogs.up_mut() else {
        panic!("Change Icon is up");
    };
    assert_eq!(name, "sub");
    assert!(matches!(
        form.control("ci_list"),
        Some(Control::IconList(l)) if l.picked() == Some("folder")
    ));
    ex.take_up();
    ex.icon_chosen(Some("folder-music".to_string()), &mut ctx);
    assert!(ex.props.as_ref().is_some_and(|p| p.dirty()));
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(reprisefs::meta::folder_icon(&sub).as_deref(), Some("folder-music"));

    ex.props_outcome(page(form::Event::Pressed(CHANGE_ICON)), &mut ctx);
    ex.dialog_outcome(form::Event::Pressed(CHANGE_ICON_RESTORE), &mut ctx);
    ex.dialog_outcome(form::Event::Pressed(CHANGE_ICON_OK), &mut ctx);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(reprisefs::meta::folder_icon(&sub), None, "the standard folder");
}

#[test]
fn the_wheel_scrolls_the_change_icon_list() {
    use crate::Explorer;
    use repriseapp::Event;
    use reprisekit::controls::iconlist::IconList;
    use reprisekit::pointer::WHEEL_ROWS;
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.folder("sub");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&sub, "sub", "sub", &mut ctx);
    ex.finish_puts(&mut ctx);
    let page = |ev| reprisekit::controls::propsheet::Event::Page(2, ev);
    ex.props_outcome(page(form::Event::Pressed(CHANGE_ICON)), &mut ctx);
    fn list(ex: &mut Explorer) -> (reprisekit::raster::Rect, &mut IconList) {
        match ex.dialogs.up_mut() {
            Some(crate::dialogs::Dialog::ChangeIcon { form, .. }) => {
                let it = form.item_mut("ci_list").expect("the list");
                match &mut it.control {
                    Control::IconList(l) => (it.rect, l),
                    _ => unreachable!(),
                }
            }
            _ => panic!("Change Icon is up"),
        }
    }
    let (r, l) = list(&mut ex);
    let n = 80;
    l.names = (0..n).map(|k| format!("i{k}")).collect();
    l.icons = vec![None; n];
    l.left = 0;
    ex.dialog_event(
        Event::Pointer(PointerInput::Scroll { x: r.x + 20, y: r.y + 20, rows: WHEEL_ROWS }),
        &mut ctx,
    );
    assert_eq!(list(&mut ex).1.left, 1, "one notch, one column");
}

#[test]
fn apply_keeps_the_sheet_on_its_tab_and_the_focus_out_of_the_name() {
    use reprisekit::controls::form::OK;
    use reprisekit::controls::propsheet::APPLY;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (shell, a) = (dir.path().join("shell.desktop"), dir.path().join("a.txt"));
    reprisefs::apps::write_launcher(
        &shell,
        "[Desktop Entry]\nType=Application\nName=Shell\nExec=/bin/sh\n",
    )
    .expect("write");
    std::fs::write(&a, "a").expect("write");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let open_tab = |ex: &crate::Explorer| {
        let tabs = &ex.props.as_ref().expect("the sheet").sheet.tabs;
        tabs.labels[tabs.open].clone()
    };
    for (path, tab, focus, then) in
        [(&shell, 0, APPLY, OK), (&a, 1, SUMMARY_IDS[2], SUMMARY_IDS[2])]
    {
        sheet_up(&mut ex, path, &mut ctx);
        let p = ex.props.as_mut().expect("the sheet");
        p.sheet.tabs.open = 0;
        p.sheet.open_mut().set_check(READ_ONLY, true);
        p.sheet.tabs.open = tab;
        p.sheet.set_apply_enabled(true);
        assert!(p.sheet.focus_control(focus));
        let was = p.sheet.tabs.labels[tab].clone();
        let id = p.id;
        ex.props_outcome(propsheet::Event::Apply, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            ex.acting.is_empty() && ex.props_due.is_none()
        });
        assert_eq!(ex.props.as_ref().map(|p| p.id), Some(id));
        assert_eq!(open_tab(&ex), was, "{} stays on {was}", path.display());
        let page = ex.props.as_ref().expect("the sheet").sheet.open();
        assert_eq!(page.focus().map(|i| page.items[i].id), Some(then), "from {focus}");
    }
    sheet_up(&mut ex, &shell, &mut ctx);
    assert_eq!(open_tab(&ex), "Shortcut", "a sheet opened afresh");
}

#[test]
fn a_launchers_shortcut_tab_writes_its_keys() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("shell.desktop");
    reprisefs::apps::write_launcher(
        &path,
        "[Desktop Entry]\nType=Application\nName=Shell\nComment[de]=Eine Shell\nExec=/bin/sh\n",
    )
    .expect("write");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&path, "Shell", "Shell", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    assert_eq!(p.sheet.tabs.labels, ["General", "Shortcut", "Compatibility"]);
    assert_eq!(p.sheet.tabs.open, 1);
    let page = p.sheet.open_mut();
    page.focus_id(SHORTCUT_IDS[1]);
    type_into(page, "/tmp");
    assert!(p.dirty());
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "[Desktop Entry]\nType=Application\nName=Shell\nComment[de]=Eine Shell\nExec=/bin/sh\nPath=/tmp\n"
    );

    let on_page = |ev| reprisekit::controls::propsheet::Event::Page(1, ev);
    let reply = ex.props_outcome(on_page(form::Event::Pressed(FIND_TARGET)), &mut ctx);
    assert_eq!(
        reply.spawn,
        [vec![std::ffi::OsString::from("reprise-explorer"), "--select".into(), "/bin/sh".into()]]
    );
    assert!(ex.props.is_some());

    ex.props_outcome(on_page(form::Event::Pressed(CHANGE_ICON)), &mut ctx);
    let Some(crate::dialogs::Dialog::ChangeIcon { form, .. }) = ex.dialog() else {
        panic!("Change Icon is up");
    };
    assert!(form.item(CHANGE_ICON_RESTORE).is_none(), "a launcher's box");
    ex.take_up();
    ex.icon_chosen(Some("utilities-terminal".to_string()), &mut ctx);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none());
    let text = std::fs::read_to_string(&path).expect("read");
    assert!(text.ends_with("Path=/tmp\nIcon=utilities-terminal\n"), "{text}");
}

#[test]
fn the_name_field_of_a_launchers_sheet_holds_its_label_and_leaves_the_files_name() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("My link.desktop");
    let text = |name: &str| format!("[Desktop Entry]\nType=Application\nName={name}\nExec=true\n");
    reprisefs::apps::write_launcher(&path, &text("My link")).expect("write");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.undos.push(reprisefs::undo::Undoable::New(path.clone(), None));
    ex.open_properties(&path, "My link", "My link", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_tab(0);
    assert_eq!((p.name().as_str(), p.dirty()), ("My link", false));
    type_sheet_name(&mut ex, "Sums");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(std::fs::read_to_string(&path).expect("the same file"), text("Sums"));
    assert_eq!(ex.undos.label(), None, "as after F2, there is nothing older to undo past it");
    let p = ex.props.as_ref().expect("the sheet");
    assert_eq!((p.name().as_str(), p.dirty()), ("Sums", false));
}

#[test]
fn a_start_menu_entry_of_ones_own_has_change_icon() {
    // The Start menu's entries carry neither the execute bit nor Allow Launching's marker.
    let _guard = lock(&crate::tests::TRASH_ENV);
    // Sets the tests' data home.
    let mut ctx = crate::tests::test_ctx();
    let apps = (reprisexdg::data_home().expect("a data home")).join("applications");
    std::fs::create_dir_all(&apps).expect("mkdir");
    let path = apps.join("reprise-test-change-icon.desktop");
    let text = "[Desktop Entry]\nType=Application\nName=Tool\nExec=/bin/sh\n";
    std::fs::write(&path, text).expect("write");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let mut ex = crate::tests::test_explorer(crate::place::Place::Folder(apps), &mut ctx);
    ex.open_properties(&path, "Tool", "Tool", &mut ctx);
    let tabs = &ex.props.as_ref().expect("the sheet").sheet.tabs;
    let shortcut = tabs.labels.iter().position(|l| l == "Shortcut");
    assert_eq!(shortcut, Some(tabs.open), "{:?}", tabs.labels);

    let pressed = propsheet::Event::Page(tabs.open, form::Event::Pressed(CHANGE_ICON));
    ex.props_outcome(pressed, &mut ctx);
    assert!(matches!(ex.dialog(), Some(crate::dialogs::Dialog::ChangeIcon { .. })));
    ex.take_up();
    ex.icon_chosen(Some("utilities-terminal".to_string()), &mut ctx);
    ex.props_outcome(propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    let written = std::fs::read_to_string(&path).expect("read");
    assert_eq!(written, format!("{text}Icon=utilities-terminal\n"));
    let mode = path.metadata().expect("stat").permissions().mode();
    assert_eq!(mode & 0o777, 0o644);
    std::fs::remove_file(&path).expect("remove");
}

#[test]
fn a_picture_of_ones_own_becomes_a_shortcuts_icon() {
    use reprisekit::controls::filesheet::CHANGE_ICON_BROWSE;
    use reprisekit::raster::{Canvas, to_png_with_alpha};
    let _env = lock(&crate::tests::TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    let at = |name: &str| dir.path().join(name);
    let path = at("tool.desktop");
    let text = "[Desktop Entry]\nType=Application\nName=Tool\nExec=/bin/sh\nIcon=tool\n";
    reprisefs::apps::write_launcher(&path, text).expect("write");
    let mut wide = Canvas::new(600, 300);
    wide.fill_rect(wide.bounds(), reprisekit::theme::Color::rgb(0x20, 0x40, 0x60));
    std::fs::write(at("wide.png"), to_png_with_alpha(&wide)).expect("write");
    std::fs::write(at("notes.txt"), "no picture").expect("write");

    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&path, "Tool", "Tool", &mut ctx);
    let on_page = |ev| reprisekit::controls::propsheet::Event::Page(1, ev);
    ex.props_outcome(on_page(form::Event::Pressed(CHANGE_ICON)), &mut ctx);
    ex.dialog_outcome(form::Event::Pressed(CHANGE_ICON_BROWSE), &mut ctx);
    assert!(ex.picture_browse().is_some());
    assert_eq!(ex.parent_of(PICTURE_BROWSE), ex.dialog_win());
    ex.picture_browse_event(repriseapp::Event::CloseRequest, &mut ctx);

    let is_box = |ex: &crate::Explorer| matches!(ex.dialog(), Some(Dialog::ChangeIcon { .. }));
    ex.icon_picture_picked(at("notes.txt"), &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| !is_box(ex));
    let Some(Dialog::Message { .. }) = ex.dialog() else {
        panic!("a box says that it is no picture");
    };
    ex.dialog_outcome(form::Event::Cancel, &mut ctx);
    ex.raise_waiting(repriseapp::Reply::none(), &mut ctx);
    assert!(is_box(&ex), "Change Icon is back");

    let picked = |ex: &crate::Explorer| match ex.dialog() {
        Some(Dialog::ChangeIcon { form, .. }) => {
            reprisekit::controls::filesheet::change_icon_picked(form)
        }
        _ => None,
    };
    ex.icon_picture_picked(at("wide.png"), &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        picked(ex).is_some_and(|n| n.starts_with('/'))
    });
    let icon = PathBuf::from(picked(&ex).expect("the picture is picked"));
    assert!(!icon.exists(), "nothing is written before OK");
    ex.dialog_outcome(form::Event::Pressed(CHANGE_ICON_OK), &mut ctx);
    ctx.theme = ctx.theme.with_text_size(200);
    ex.follow_sheet_icons(&mut ctx);
    repriseapp::iconjobs::decode_now(&mut ctx.icons);
    ex.land_sheet_icons(&mut ctx);
    let page = &ex.props.as_ref().expect("the sheet").sheet.pages[1];
    let Some(Control::Picture { canvas: Some(c), .. }) = page.item("icon").map(|i| &i.control)
    else {
        panic!("the Shortcut page has an icon");
    };
    assert_eq!((c.width, c.get(32, 32)), (64, 0xFF20_4060), "still the picture picked");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    let written = std::fs::read_to_string(&path).expect("read");
    assert!(written.ends_with(&format!("Icon={}\n", icon.display())), "{written}");
    let png = std::fs::read(&icon).expect("the picture is in its place");
    let own = reprisekit::icontheme::png_to_canvas(&png, 1024).expect("a PNG");
    assert_eq!((own.width, own.height), (256, 256));
    assert_eq!((own.pixels[0], own.pixels[128 * 256]), (0, 0xFF20_4060));

    ex.open_properties(&path, "Tool", "Tool", &mut ctx);
    ex.icon_chosen(Some("utilities-terminal".to_string()), &mut ctx);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(icon.exists(), "a copy of the shortcut may wear it");
}

#[test]
fn a_symlinks_shortcut_tab_points_it_elsewhere() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    std::fs::create_dir(real.join("Documents")).expect("mkdir");
    std::fs::create_dir(real.join("Music")).expect("mkdir");
    let link = real.join("Docs");
    std::os::unix::fs::symlink("Documents", &link).expect("symlink");
    let (mut ctx, mut ex) = folder_window(&real);
    ex.open_properties(&link, "Docs", "Docs", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    assert_eq!(p.sheet.tabs.labels, ["General", "Shortcut"]);
    assert_eq!(p.sheet.tabs.open, 1);
    assert_eq!(p.sheet.pages[0].label("v_type"), Some("Shortcut"));
    assert_eq!(p.sheet.pages[0].label("v_desc"), Some("Documents"));
    assert_eq!(p.sheet.open().label("sc_type"), Some("File Folder"));
    let folder = crate::place::shown(&real);
    assert_eq!(p.sheet.open().label("sc_where").unwrap(), folder, "the whole path");

    let on_page = |ev| reprisekit::controls::propsheet::Event::Page(1, ev);
    let reply = ex.props_outcome(on_page(form::Event::Pressed(FIND_TARGET)), &mut ctx);
    assert_eq!(
        reply.spawn,
        [vec![
            std::ffi::OsString::from("reprise-explorer"),
            "--select".into(),
            real.join("Documents").into_os_string()
        ]]
    );

    let p = ex.props.as_mut().expect("the sheet stays up");
    let page = p.sheet.open_mut();
    page.focus_id(SHORTCUT_IDS[0]);
    page.key(form::Key::Edit(reprisekit::textedit::EditKey::SelectAll));
    type_into(page, "Music");
    assert!(p.dirty());
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none());
    assert_eq!(std::fs::read_link(&link).expect("still a link"), std::path::PathBuf::from("Music"));
}

#[test]
fn a_web_links_web_document_tab_writes_its_url() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("ex.desktop");
    let text = reprisefs::apps::link_text("Example", "https://example.org/").expect("text");
    reprisefs::apps::write_launcher(&path, &text).expect("write");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&path, "Example", "Example", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    assert_eq!(p.sheet.tabs.labels, ["General", "Web Document"]);
    assert_eq!(p.sheet.tabs.open, 1);
    let page = p.sheet.open_mut();
    assert_eq!(
        page.focused_edit().and_then(|e| e.copy_text()).as_deref(),
        Some("https://example.org/")
    );
    page.focus_id(SHORTCUT_IDS[0]);
    page.key(form::Key::Edit(reprisekit::textedit::EditKey::End { select: false }));
    type_into(page, "news");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none());
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        text.replace("URL=https://example.org/", "URL=https://example.org/news")
    );
}

#[test]
fn change_reads_a_links_target_off_the_loop() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    real.file("notes.txt", "notes");
    let link = real.join("link.txt");
    std::os::unix::fs::symlink("notes.txt", &link).expect("symlink");
    let (mut ctx, mut ex) = folder_window(&real);
    sheet_up(&mut ex, &link, &mut ctx);
    let sheet = ex.props.as_ref().map(|p| p.id);
    let closed = crate::tests::Held::reads(&mut ex);
    ex.choose_program_for(&link, sheet, &mut ctx);
    assert!(ex.dialog().is_none(), "no chooser before the read lands");

    closed.let_go(&mut ex);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    match ex.dialog() {
        Some(Dialog::ChooseProgram(c)) => assert_eq!(c.path, real.join("notes.txt")),
        _ => panic!("the chooser is up"),
    }
}

#[test]
fn find_target_answering_late_selects_it_on_a_later_wake() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    std::fs::create_dir(real.join("Documents")).expect("mkdir");
    let link = real.join("Docs");
    std::os::unix::fs::symlink("Documents", &link).expect("symlink");
    let (mut ctx, mut ex) = crate::tests::folder_window(real.clone());
    ex.open_properties(&link, "Docs", "Docs", &mut ctx);
    assert!(ex.props.is_some());
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    let on_page = |ev| reprisekit::controls::propsheet::Event::Page(1, ev);
    let reply = ex.props_outcome(on_page(form::Event::Pressed(FIND_TARGET)), &mut ctx);
    assert!(reply.spawn.is_empty(), "nothing before the read lands");

    drop(closed);
    ex.held = None;
    let end = std::time::Instant::now() + crate::LIST_WAIT;
    let reply = loop {
        assert!(std::time::Instant::now() < end, "the read landed");
        std::thread::sleep(std::time::Duration::from_millis(10));
        let reply = ex.wake(&mut ctx);
        if !reply.spawn.is_empty() {
            break reply;
        }
    };
    assert_eq!(
        reply.spawn,
        [vec![
            std::ffi::OsString::from("reprise-explorer"),
            "--select".into(),
            real.join("Documents").into_os_string()
        ]]
    );
}

#[test]
fn closing_the_sheet_under_its_attribute_question_writes_nothing_and_leaves_no_box() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.folder("Reports");
    full.file("a.txt", "a");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&full, "Reports", "Reports", &mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_mut().set_check(HIDDEN, true);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    assert!(matches!(ex.dialog(), Some(crate::dialogs::Dialog::AttrConfirm(_))));

    ex.event(PROPS, repriseapp::Event::CloseRequest, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none());
    assert!(ex.dialogs.is_empty());
    assert!(full.exists(), "the folder is not hidden");
}

#[test]
fn closing_the_sheet_takes_its_boxes_and_leaves_the_folder_windows() {
    for name in ["its chooser in front, closed", "its box waiting behind, Cancel"] {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.file("notes.txt", "notes");
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.open_properties(&path, "notes.txt", "notes.txt", &mut ctx);
        let sheet = ex.props.as_ref().map(|p| p.id);
        if name.starts_with("its chooser") {
            ex.choose_program_for(&path, sheet, &mut ctx);
            ex.message_box("Explorer", "x", &mut ctx);
            assert!(matches!(ex.dialog(), Some(Dialog::ChooseProgram(_))));
            ex.event(PROPS, repriseapp::Event::CloseRequest, &mut ctx);
        } else {
            ex.message_box("Explorer", "x", &mut ctx);
            ex.advanced_attributes(FOLDER, None, &mut ctx);
            assert_eq!(ex.dialogs.len(), 2);
            ex.props_outcome(reprisekit::controls::propsheet::Event::Cancel, &mut ctx);
        }
        assert!(ex.props.is_none(), "{name}: the sheet closes");
        assert_eq!(ex.dialogs.len(), 1, "{name}: its box is gone");
        assert!(matches!(ex.dialog(), Some(Dialog::Message { .. })), "{name}");
    }
}

#[test]
fn a_set_question_whose_sheet_a_landing_write_closed_writes_nothing() {
    // A set's question carries its own paths.
    let dir = tempfile::tempdir().expect("a temp dir");
    let paths: Vec<PathBuf> = ["a.txt", "b.txt"].iter().map(|n| dir.path().join(n)).collect();
    for p in &paths {
        std::fs::write(p, "x").expect("write");
    }
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    let n = ex.items.len();
    ex.sv.selection.select_all(n);
    ex.properties(&mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_mut().expect("the combined sheet");
    p.sheet.open_mut().set_check_state(READ_ONLY, CheckState::On);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    assert!(ex.props.is_some());
    let form =
        attr_form(&AttrMoves::default(), Some(true), filesheet::Subject::Set { has_dir: false });
    ex.raise(Dialog::AttrConfirm(AttrConfirm {
        set: Some(paths.clone()),
        moves: Moves { hidden: Some(true), ..Moves::default() },
        close: false,
        form,
    }));
    drop(writing);
    ex.held = None;
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none(), "OK's write closed the sheet");

    ex.dialog_outcome(reprisekit::controls::form::Event::Pressed(ATTR_OK), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialogs.is_empty());
    assert!(paths.iter().all(|p| p.exists()), "nothing is hidden");
}

#[test]
fn a_sheets_box_covers_the_sheet_and_a_plain_box_the_folder_window() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.file("a.txt", "a");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    ex.advanced_attributes(FOLDER, None, &mut ctx);
    assert_eq!(ex.parent_of(crate::DIALOG), PROPS);
    assert_eq!(ex.parent_of(crate::PROGRAM_BROWSE), crate::DIALOG);
    assert_eq!(ex.parent_of(PROPS), MAIN);

    ex.dismiss_up(&mut ctx);
    ex.message_box("Explorer", "x", &mut ctx);
    assert_eq!(ex.parent_of(crate::DIALOG), MAIN);
}

/// Types `name` into the sheet's Name field.
fn type_sheet_name(ex: &mut crate::Explorer, name: &str) {
    if let Some(Item { control: Control::Edit { edit, .. }, .. }) =
        ex.props.as_mut().expect("the sheet").sheet.open_mut().item_mut(NAME)
    {
        *edit = TextEdit::new(name, false);
    }
}

#[test]
fn a_refusal_the_sheet_raises_covers_the_sheet_and_leaves_with_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&a, "a", "a", &mut ctx);
    ex.finish_puts(&mut ctx);
    type_sheet_name(&mut ex, "b");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if *text == reprisefs::names::taken_text("a.txt"))
    );
    assert_eq!(ex.parent_of(ex.dialog_win()), PROPS);
    ex.message_box("Explorer", "about the folder", &mut ctx);
    type_sheet_name(&mut ex, "a");

    ex.open_properties(&b, "b", "b", &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.props_child().map(|c| c.title).as_deref(), Some("b Properties"));
    assert_eq!(ex.dialogs.len(), 1, "the refusal left with a.txt's sheet");
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if text == "about the folder")
    );
    assert_eq!(ex.parent_of(ex.dialog_win()), MAIN);
}

#[test]
fn a_failed_attribute_write_covers_the_sheet_read_again_after_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.file("a.txt", "a");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    ex.finish_puts(&mut ctx);
    let gone = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let sheet = ex.props.as_ref().expect("the sheet").id;
    ex.attrs_written(Err(gone), &f, false, sheet, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_some());
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if text.starts_with("Cannot change a.txt"))
    );
    assert_eq!(ex.parent_of(ex.dialog_win()), PROPS);
}

#[test]
fn a_sheets_apply_past_its_deadline_gives_up_over_the_sheet() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.file("a.txt", "a");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&f, "a", "a", &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.action_deadline = std::time::Duration::from_millis(20);
    let writing = crate::tests::Held::reads(&mut ex);
    type_sheet_name(&mut ex, "c");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert_eq!(ex.parent_of(ex.dialog_win()), PROPS);
    writing.let_go(&mut ex);
}

#[test]
fn a_sheet_edited_since_its_ok_stays_up_on_its_renamed_file_when_the_late_answer_comes() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let [file, renamed, again] = ["a.txt", "b.txt", "typed since.txt"].map(|n| dir.path().join(n));
    std::fs::write(&file, "a").expect("write");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    ex.open_properties(&file, "a.txt", "a.txt", &mut ctx);
    ex.finish_puts(&mut ctx);
    let sheet = ex.props.as_ref().expect("the sheet").id;
    type_sheet_name(&mut ex, "typed since.txt");
    std::fs::rename(&file, &renamed).expect("rename");
    let then = move |ex: &mut crate::Explorer, ctx: &mut repriseapp::Ctx| {
        _ = ex.follow_rename(&file, &renamed, ctx);
        ex.attrs_written(Ok(()), &renamed, true, sheet, ctx)
    };
    let action = crate::acting::Action::changes("Properties").of(sheet);
    crate::acting::tests::answered_late(&mut ex, &mut ctx, (action, dir.path()), Vec::new, then);
    let name = ex.props.as_ref().map(|p| p.name());
    assert_eq!(name.as_deref(), Some("typed since.txt"));
    assert_eq!(ex.props.as_ref().map(|p| &*p.caption), Some("b.txt"));

    ex.dismiss_up(&mut ctx);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none() && again.exists());
}

#[test]
fn a_sheets_name_and_hidden_box_follow_a_rename_so_that_ok_writes_only_what_was_changed_there() {
    // The name in the sheet, the one it gets elsewhere, whether Hidden is ticked before that, and
    // the name after OK.
    for (opened, renamed, hide, end) in [
        ("a.txt", "b.txt", false, "b.txt"),
        ("a.txt", ".a.txt", false, ".a.txt"),
        (".a.txt", "a.txt", false, "a.txt"),
        ("a.txt", "b.txt", true, ".b.txt"),
    ] {
        let dir = tempfile::tempdir().expect("a temp dir");
        let [from, to, end] = [opened, renamed, end].map(|n| dir.path().join(n));
        std::fs::write(&from, "a").expect("write");
        let (mut ctx, mut ex) = folder_window(dir.path());
        sheet_up(&mut ex, &from, &mut ctx);
        if hide {
            ex.props.as_mut().expect("the sheet").general_mut().set_check(filesheet::HIDDEN, true);
        }
        std::fs::rename(&from, &to).expect("rename");
        _ = ex.follow_rename(&from, &to, &mut ctx);
        ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert!(ex.props.is_none() && end.exists(), "{opened} to {renamed}, ticked: {hide}");
    }
}

#[test]
fn a_sheets_title_and_location_follow_a_rename_of_its_item_and_of_the_folder_above() {
    for (several, titled, at) in
        [(false, "c.txt Properties", ""), (true, "c.txt, ... Properties", "All in ")]
    {
        let dir = tempfile::tempdir().expect("a temp dir");
        let [old, new] = ["old", "R&D"].map(|n| dir.path().join(n));
        std::fs::create_dir(&old).expect("mkdir");
        for n in ["a.txt", "b.txt"] {
            std::fs::write(old.join(n), "a").expect("write");
        }
        let (mut ctx, mut ex) = folder_window(&old);
        if several {
            ex.sv.selection.select_all(2);
            ex.properties(&mut ctx);
            crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
        } else {
            sheet_up(&mut ex, &old.join("a.txt"), &mut ctx);
        }
        _ = ex.follow_rename(&old.join("a.txt"), &old.join("c.txt"), &mut ctx);
        assert_eq!(ex.props_child().expect("the sheet").title, titled);
        _ = ex.follow_rename(&old, &new, &mut ctx);
        assert_eq!(row_value(&ex, "v_loc"), format!("{at}{}/R&&D", dir.path().display()));
    }
}

#[test]
fn a_first_write_that_answers_late_leaves_the_name_to_the_next_ok() {
    use reprisekit::controls::propsheet::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (file, renamed) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&file, "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let place = crate::place::Place::Folder(dir.path().to_path_buf());
    let mut ex = crate::tests::test_explorer(place, &mut ctx);
    ex.open_properties(&file, "a.txt", "a.txt", &mut ctx);
    ex.finish_puts(&mut ctx);
    type_sheet_name(&mut ex, "b.txt");
    for late in [true, false] {
        ex.late = late;
        ex.props_outcome(Event::Ok, &mut ctx);
        ex.late = false;
        ex.finish_puts(&mut ctx);
        assert_eq!((file.exists(), renamed.exists()), (late, !late));
        assert_eq!(ex.props.is_some(), late, "the sheet stays with what is left to write");
    }
}

/// Opens `path`'s sheet and waits till it is up.
fn sheet_up(ex: &mut crate::Explorer, path: &Path, ctx: &mut repriseapp::Ctx) {
    let name = path.file_name().expect("a name").to_string_lossy();
    ex.open_properties(path, &name, &name, ctx);
    crate::tests::wake_until(ex, ctx, |ex| ex.props.as_ref().is_some_and(|p| p.info.path == path));
}

#[test]
fn another_items_sheet_asks_before_it_takes_the_place_of_one_with_changes() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let [a, b] = ["a.txt", "b.txt"].map(|n| dir.path().join(n));
    for f in [&a, &b] {
        std::fs::write(f, "x").expect("write");
    }
    let mut ctx = crate::tests::test_ctx();
    let folder = crate::place::Place::Folder(dir.path().to_path_buf());
    let mut ex = crate::tests::test_explorer(folder, &mut ctx);
    sheet_up(&mut ex, &a, &mut ctx);
    type_sheet_name(&mut ex, "b.txt");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    assert!(ex.dialog().is_some(), "the name is taken");
    let shown = |ex: &crate::Explorer| ex.props.as_ref().map(|p| p.info.path.clone());
    for (answer, left, raised) in [(1, &a, None), (0, &b, Some(PROPS))] {
        ex.open_properties(&b, "b.txt", "b.txt", &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            matches!(ex.dialog(), Some(crate::dialogs::Dialog::Question { .. }))
        });
        assert_eq!(shown(&ex), Some(a.clone()), "a's sheet stays while it asks");
        assert_eq!(ex.props.as_ref().map(|p| p.name()), Some("b.txt".into()));
        let reply = ex.question_answered(Some(answer), &mut ctx);
        assert_eq!(reply.raise, raised, "button {answer}");
        assert_eq!(shown(&ex).as_ref(), Some(left), "button {answer}");
    }
}

/// Ticks Read-only on the sheet up and presses Apply, with the sheet's reads and writes held
/// till `gate`'s write lock drops.
fn apply_read_only_held(
    ex: &mut crate::Explorer,
    gate: &std::sync::Arc<std::sync::RwLock<()>>,
    ctx: &mut repriseapp::Ctx,
) {
    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_mut().set_check(READ_ONLY, true);
    ex.held = Some(gate.clone());
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, ctx);
    ex.held = None;
}

/// Read-only on folder `full`'s sheet, applied and confirmed, its write held till `gate`'s
/// write lock drops.
fn confirm_read_only_held(
    ex: &mut crate::Explorer,
    full: &Path,
    gate: &std::sync::Arc<std::sync::RwLock<()>>,
    ctx: &mut repriseapp::Ctx,
) {
    sheet_up(ex, full, ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_mut().set_check(READ_ONLY, true);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, ctx);
    let Some(crate::dialogs::Dialog::AttrConfirm(a)) = ex.take_up() else {
        panic!("Confirm Attribute Changes is up");
    };
    ex.held = Some(gate.clone());
    ex.attrs_confirmed(a, ctx);
    ex.held = None;
}

#[test]
fn a_failure_landing_after_its_sheet_was_replaced_covers_the_folder_window() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (full, b) = (dir.path().join("Reports"), dir.path().join("b.txt"));
    std::fs::create_dir_all(full.join("sub")).expect("mkdir");
    std::fs::write(&b, "b").expect("write");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    confirm_read_only_held(&mut ex, &full, &gate, &mut ctx);
    sheet_up(&mut ex, &b, &mut ctx);
    std::fs::remove_dir_all(&full).expect("rm");
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if text.starts_with("Cannot change Reports"))
    );
    assert_eq!(ex.parent_of(ex.dialog_win()), repriseapp::MAIN);
    assert_eq!(ex.props.as_ref().map(|p| p.info.path.clone()), Some(b));
    ex.props_event(repriseapp::Event::CloseRequest, &mut ctx);
    assert!(ex.dialog().is_some());
}

#[test]
fn an_error_raised_just_before_another_files_sheet_goes_up_stays_over_the_folder_window() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    sheet_up(&mut ex, &a, &mut ctx);
    let id = ex.props.as_ref().expect("a's sheet").id;
    let advanced = propsheet::Event::Page(0, form::Event::Pressed(ADVANCED));
    ex.props_outcome(advanced, &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let reading = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.open_properties(&b, "b.txt", "b.txt", &mut ctx);
    ex.held = None;
    let text = "Cannot change a.txt".to_string();
    ex.message_over(Some(id), "Properties", text, &mut ctx);
    drop(reading);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.props.as_ref().is_some_and(|p| p.info.path == b)
    });
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if text == "Cannot change a.txt")
    );
    assert_eq!(ex.dialogs.len(), 1, "Advanced left with a's sheet");
    assert_eq!(ex.parent_of(ex.dialog_win()), repriseapp::MAIN);
    ex.props_event(repriseapp::Event::CloseRequest, &mut ctx);
    assert!(ex.dialog().is_some(), "b's sheet closing leaves a's error");
}

#[test]
fn a_read_after_apply_landing_after_its_sheet_was_replaced_leaves_the_new_sheet() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (full, b) = (dir.path().join("Reports"), dir.path().join("b.txt"));
    std::fs::create_dir_all(full.join("sub")).expect("mkdir");
    std::fs::write(&b, "b").expect("write");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    confirm_read_only_held(&mut ex, &full, &gate, &mut ctx);
    sheet_up(&mut ex, &b, &mut ctx);
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.acting.is_empty() && ex.props_due.is_none()
    });
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode();
    assert_eq!(mode(&full) & 0o222, 0, "the write landed");
    assert_eq!(ex.props.as_ref().map(|p| p.info.path.clone()), Some(b));
    assert_eq!(ex.props_child().map(|c| c.title).as_deref(), Some("b.txt Properties"));
    assert!(ex.dialog().is_none());
    for p in [full.join("sub"), full.clone()] {
        std::fs::set_permissions(&p, PermissionsExt::from_mode(0o755)).expect("chmod back");
    }
}

#[test]
fn a_sets_read_after_apply_landing_after_its_sheet_was_replaced_leaves_the_new_sheet() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let [a, b, c] = ["a.txt", "b.txt", "c.txt"].map(|n| dir.path().join(n));
    for f in [&a, &b, &c] {
        std::fs::write(f, "x").expect("write");
    }
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    ex.open_paths_properties(&[a, b], &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.props.as_ref().is_some_and(|p| p.set.is_some())
    });
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    apply_read_only_held(&mut ex, &gate, &mut ctx);
    let look = ex.progress(crate::copydlg::REMOVE).expect("the look before the write");
    assert_eq!(look.kind, reprisekit::controls::copyprogress::Kind::Attrs);
    sheet_up(&mut ex, &c, &mut ctx);
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.acting.is_empty() && ex.props_due.is_none()
    });
    let p = ex.props.as_ref().expect("a sheet");
    assert!(p.set.is_none(), "the set's read leaves c.txt's sheet");
    assert_eq!(p.info.path, c);
    assert_eq!(ex.props_child().expect("the sheet").title, "c.txt Properties");
}

#[test]
fn a_question_due_after_its_sheet_was_replaced_is_not_asked() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (full, b) = (dir.path().join("Reports"), dir.path().join("b.txt"));
    std::fs::create_dir_all(full.join("sub")).expect("mkdir");
    std::fs::write(&b, "b").expect("write");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    sheet_up(&mut ex, &full, &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    apply_read_only_held(&mut ex, &gate, &mut ctx);
    sheet_up(&mut ex, &b, &mut ctx);
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
    assert!(ex.dialog().is_none(), "nothing asked over b.txt's sheet");
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode();
    assert_ne!(mode(&full) & 0o200, 0, "Reports is left writable");
    assert_ne!(mode(&b) & 0o200, 0, "b.txt is left writable");
}

#[test]
fn an_apply_landing_after_its_sheet_was_replaced_writes_the_file_it_was_for() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    sheet_up(&mut ex, &a, &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    apply_read_only_held(&mut ex, &gate, &mut ctx);
    sheet_up(&mut ex, &b, &mut ctx);
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.acting.is_empty() && ex.props_due.is_none()
    });
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode();
    assert_eq!(mode(&a) & 0o222, 0, "a.txt is read-only");
    assert_ne!(mode(&b) & 0o200, 0, "b.txt is left writable");
    assert_eq!(ex.props.as_ref().map(|p| p.info.path.clone()), Some(b));
}

/// Presses `ev` (Apply or OK) on the sheet up, with its reads and writes held till `gate`'s
/// write lock drops.
fn press_held(
    ex: &mut crate::Explorer,
    ev: reprisekit::controls::propsheet::Event,
    gate: &std::sync::Arc<std::sync::RwLock<()>>,
    ctx: &mut repriseapp::Ctx,
) {
    ex.held = Some(gate.clone());
    ex.props_outcome(ev, ctx);
    ex.held = None;
}

#[test]
fn a_rename_landing_after_the_same_files_sheet_was_opened_again_moves_the_new_sheet() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    sheet_up(&mut ex, &a, &mut ctx);
    type_sheet_name(&mut ex, "b.txt");
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    press_held(&mut ex, Sheet::Apply, &gate, &mut ctx);
    ex.props_event(repriseapp::Event::CloseRequest, &mut ctx);
    sheet_up(&mut ex, &a, &mut ctx);
    let reopened = ex.props.as_ref().expect("the sheet").id;
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.acting.is_empty() && ex.props_due.is_none()
    });
    assert!(b.exists());
    let p = ex.props.as_ref().expect("the reopened sheet stays up");
    assert_eq!(p.id, reopened);
    assert_eq!(p.info.path, b);
    assert_eq!(ex.props_child().expect("the sheet").title, "b.txt Properties");
}

#[test]
fn an_ok_landing_after_its_sheet_was_replaced_leaves_the_new_sheet_up() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    sheet_up(&mut ex, &a, &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_mut().set_check(READ_ONLY, true);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    press_held(&mut ex, Sheet::Ok, &gate, &mut ctx);
    sheet_up(&mut ex, &b, &mut ctx);
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.acting.is_empty() && ex.props_due.is_none()
    });
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode();
    assert_eq!(mode(&a) & 0o222, 0, "a.txt is read-only");
    assert_ne!(mode(&b) & 0o200, 0, "b.txt is left writable");
    assert_eq!(ex.props.as_ref().map(|p| p.info.path.clone()), Some(b));
}

#[test]
fn a_question_due_after_its_sheet_closed_is_not_asked_and_nothing_it_held_is_written() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.path().join("Reports");
    std::fs::create_dir_all(full.join("sub")).expect("mkdir");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    sheet_up(&mut ex, &full, &mut ctx);
    type_sheet_name(&mut ex, "Done");
    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_mut().set_check(READ_ONLY, true);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    press_held(&mut ex, Sheet::Apply, &gate, &mut ctx);
    ex.props_event(repriseapp::Event::CloseRequest, &mut ctx);
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
    assert!(ex.dialog().is_none());
    assert!(full.exists(), "Reports keeps its name");
    assert!(!dir.path().join("Done").exists());
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode();
    assert_ne!(mode(&full) & 0o200, 0, "Reports is left writable");
}

#[test]
fn a_rename_landing_after_its_sheet_was_replaced_renames_its_own_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let [a, b, c] = ["a.txt", "b.txt", "c.txt"].map(|n| dir.path().join(n));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    sheet_up(&mut ex, &a, &mut ctx);
    type_sheet_name(&mut ex, "c.txt");
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    press_held(&mut ex, Sheet::Apply, &gate, &mut ctx);
    sheet_up(&mut ex, &b, &mut ctx);
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.acting.is_empty() && ex.props_due.is_none()
    });
    assert_eq!(std::fs::read_to_string(&c).ok().as_deref(), Some("a"));
    assert_eq!(std::fs::read_to_string(&b).ok().as_deref(), Some("b"));
    let p = ex.props.as_ref().expect("b.txt's sheet");
    assert_eq!(p.info.path, b);
    assert_eq!(ex.props_child().expect("the sheet").title, "b.txt Properties");
}

#[test]
fn a_change_landing_after_its_sheet_was_replaced_raises_no_chooser() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
    sheet_up(&mut ex, &a, &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    press_held(&mut ex, Sheet::Page(0, form::Event::Pressed(CHANGE)), &gate, &mut ctx);
    sheet_up(&mut ex, &b, &mut ctx);
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
    assert!(ex.dialog().is_none(), "no chooser over b.txt's sheet");
}

#[test]
fn choose_picture_gives_a_folder_its_picture_and_restore_default_clears_it() {
    // The kept path is relative inside the folder.
    use reprisekit::controls::filesheet::{CHOOSE_PICTURE, RESTORE_PICTURE};
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.folder("sub");
    let (mut ctx, mut ex) = folder_window(dir.path());
    sheet_up(&mut ex, &sub, &mut ctx);
    let enabled = |ex: &crate::Explorer, id: &str| {
        let page = &ex.props.as_ref().expect("the sheet").sheet.pages[2];
        page.enabled(id) == Some(true)
    };
    assert!(enabled(&ex, CHOOSE_PICTURE));
    assert!(!enabled(&ex, RESTORE_PICTURE), "no picture yet");

    let page = |ev| reprisekit::controls::propsheet::Event::Page(2, ev);
    ex.props_outcome(page(form::Event::Pressed(CHOOSE_PICTURE)), &mut ctx);
    ex.insides_written(std::slice::from_ref(&sub), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.picture_browse().is_some(), "over the sheet read again");
    assert!(ex.children().iter().any(|c| c.id == PICTURE_BROWSE && c.modal));
    assert_eq!(ex.parent_of(PICTURE_BROWSE), PROPS);
    ex.picture_browse_event(repriseapp::Event::CloseRequest, &mut ctx);
    assert!(ex.picture_browse().is_none());

    ex.picture_chosen(Some(sub.join("pics/cover.png")), &mut ctx);
    assert!(ex.props.as_ref().is_some_and(|p| p.dirty()));
    assert!(enabled(&ex, RESTORE_PICTURE));
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    let entry = std::fs::read_to_string(sub.join(".directory")).expect("written");
    assert_eq!(entry, "[Desktop Entry]\nX-Reprise-Picture=pics/cover.png\n");
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.props.as_ref().is_some_and(|p| p.info.own_picture.is_some())
    });
    assert!(enabled(&ex, RESTORE_PICTURE), "the sheet read again shows it");

    ex.props_outcome(page(form::Event::Pressed(RESTORE_PICTURE)), &mut ctx);
    assert!(!enabled(&ex, RESTORE_PICTURE));
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(reprisefs::meta::folder_look(&sub).1, None);
    assert!(!sub.join(".directory").exists(), "nothing left, no file");
}

#[test]
fn a_folder_without_write_access_says_so_and_keeps_its_picture() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.folder("sub");
    let entry = "[Desktop Entry]\nX-Reprise-Picture=a.png\n";
    sub.file(".directory", entry);
    std::fs::set_permissions(&sub, PermissionsExt::from_mode(0o555)).expect("chmod");
    let (mut ctx, mut ex) = folder_window(dir.path());
    sheet_up(&mut ex, &sub, &mut ctx);
    ex.picture_chosen(Some(dir.path().join("b.png")), &mut ctx);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    std::fs::set_permissions(&sub, PermissionsExt::from_mode(0o755)).expect("chmod");
    assert!(matches!(
        ex.dialog(),
        Some(crate::dialogs::Dialog::Message { text, .. })
            if text == "You do not have permission to change the picture of sub."
    ));
    assert!(ex.props.is_some());
    assert_eq!(std::fs::read_to_string(sub.join(".directory")).expect("kept"), entry);
}

#[test]
fn a_folder_whose_picture_never_answers_opens_its_sheet_at_once() {
    // The picture is a named pipe.
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.folder("sub");
    let fifo = dir.path().join("pipe.png");
    reprisebus::testbus::mkfifo(&fifo);
    let entry = format!("[Desktop Entry]\nX-Reprise-Picture={}\n", fifo.display());
    sub.file(".directory", entry);
    let (mut ctx, mut ex) = folder_window(dir.path());
    sheet_up(&mut ex, &sub, &mut ctx);
    let p = ex.props.as_ref().expect("the sheet");
    assert_eq!(p.info.own_picture.as_deref(), Some(fifo.as_path()));
    ex.picture_chosen(None, &mut ctx);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(reprisefs::meta::folder_look(&sub).1, None);
}

#[test]
fn a_drives_facts_are_its_kind_file_system_and_space() {
    let d = reprisefs::places::Drive {
        fs: "vfat".into(),
        space: reprisefs::places::Space { total: 64 << 20, free: 44 << 20, used: 16 << 20 },
        ..crate::tests::space_drive("/run/media/u/STICK", "/dev/sdb1", true)
    };
    let f = crate::props_dialog::drive_facts(&d);
    assert_eq!(f.type_name, "Removable Disk");
    assert_eq!(f.file_system, "FAT");
    assert_eq!(f.used, format_size(16 << 20), "the root's reserve is not used");
    assert_eq!(f.free, format_size(44 << 20));
    assert_eq!(f.capacity, format_size(64 << 20));
    assert_eq!(f.space, (16 << 20, 64 << 20));
    assert_eq!(f.device, "/dev/sdb1");

    let unread = reprisefs::places::Drive { space: Default::default(), ..d };
    let f = crate::props_dialog::drive_facts(&unread);
    assert_eq!([f.used, f.free, f.capacity], ["", "", ""], "no size, no space rows");
}

#[test]
fn an_unmounted_volumes_sheet_is_a_drive_sheet_without_space() {
    // Only UDisks2's facts: the device is not read.
    let device = "/dev/sdz1".to_string();
    let (mut ctx, mut ex) = crate::tests::window_at(crate::tests::test_ctx(), Place::Computer);
    let stick = Volume {
        path: "/block/sdz1".into(),
        device: device.clone(),
        disk: Some("/drives/stick".into()),
        label: Some("STICK".into()),
        full_label: "STICK".into(),
        fs_type: "vfat".into(),
        uuid: "uuid-stick".into(),
        size: 8 << 30,
        filesystem: true,
        ..Default::default()
    };
    let snap = Snapshot {
        disks: vec![Disk { path: "/drives/stick".into(), removable: true, ..Default::default() }],
        volumes: vec![stick.clone()],
        filesystems: Vec::new(),
    };
    ex.volumes_changed(snap, &mut ctx);
    let i = (ex.items.iter())
        .position(|it| it.path == std::path::Path::new(&device))
        .expect("the volume's row");
    ex.sv.selection.set_only(Some(i));

    ex.properties(&mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_ref().expect("the sheet");
    assert_eq!(ex.props_child().expect("the sheet").title, format!("STICK ({device}) Properties"));
    assert_eq!(row_value(&ex, "v_type"), "Removable Disk");
    assert_eq!(row_value(&ex, "v_fs"), "FAT");
    assert_eq!(row_value(&ex, "v_device"), device);
    assert_eq!(row_value(&ex, "v_capacity"), format_size(8 << 30));
    assert_eq!(
        [row_value(&ex, "v_used"), row_value(&ex, "v_free")],
        ["", ""],
        "no space read off an unmounted file system"
    );
    let page = p.general();
    assert!(page.item("pie").is_none());
    assert!(page.item(filesheet::EJECT).is_some(), "Eject on a removable drive");
    assert_eq!(p.volume.as_ref(), Some(&stick));
    assert_eq!(p.new_name(), Ok(None), "nothing renames the device file");
    assert!(!p.dirty());

    let base = ex.volumes.clone();
    let snap = |volumes: Vec<Volume>| Snapshot { volumes, ..base.clone() };
    let mounted = Volume { mounts: vec!["/run/media/u/STICK".into()], ..stick.clone() };
    ex.volumes_changed(snap(vec![mounted]), &mut ctx);
    assert!(ex.props.is_none(), "a mount closes the unmounted volume's sheet");

    ex.volumes_changed(snap(vec![stick]), &mut ctx);
    let i = (ex.items.iter())
        .position(|it| it.path == std::path::Path::new(&device))
        .expect("the volume's row");
    ex.sv.selection.set_only(Some(i));
    ex.properties(&mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_some());
    ex.volumes_changed(snap(Vec::new()), &mut ctx);
    assert!(ex.props.is_none(), "a volume pulled out closes its sheet");
}

#[test]
fn a_locked_volumes_sheet_says_its_file_system_is_encrypted() {
    let (mut ctx, mut ex) = crate::tests::window_at(crate::tests::test_ctx(), Place::Computer);
    let vault = Volume {
        path: "/block/sdz1".into(),
        device: "/dev/sdz1".into(),
        disk: Some("/drives/stick".into()),
        fs_type: "crypto_LUKS".into(),
        encrypted: true,
        size: 8 << 30,
        ..Default::default()
    };
    let snap = Snapshot {
        disks: vec![Disk { path: "/drives/stick".into(), removable: true, ..Default::default() }],
        volumes: vec![vault],
        filesystems: Vec::new(),
    };
    ex.volumes_changed(snap, &mut ctx);
    let i = (ex.items.iter())
        .position(|it| it.path == std::path::Path::new("/dev/sdz1"))
        .expect("the locked volume's row");
    ex.sv.selection.set_only(Some(i));

    ex.properties(&mut ctx);
    assert_eq!(row_value(&ex, "v_fs"), "Encrypted (locked)");
}

#[test]
fn a_mounted_images_sheet_is_named_as_its_row_in_computer() {
    use reprisefs::udisks::Image;
    let dir = tempfile::tempdir().expect("a folder to read for the mount");
    let (mut ctx, mut ex) = crate::tests::window_at(crate::tests::test_ctx(), Place::Computer);
    let image = Volume {
        path: "/block/loop0".into(),
        device: "/dev/loop0".into(),
        fs_type: "vfat".into(),
        uuid: "uuid-image".into(),
        size: 64 << 20,
        filesystem: true,
        mounts: vec!["/run/media/u/K6C".into()],
        image: Some(Image { file: "/home/u/k6c.img".into(), loop_path: "/block/loop0".into() }),
        ..Default::default()
    };
    let snap = Snapshot { volumes: vec![image], ..Default::default() };
    ex.volumes_changed(snap, &mut ctx);
    let read = reprisefs::places::Drive {
        space: reprisefs::places::Space { total: 64 << 20, free: 60 << 20, used: 4 << 20 },
        ..crate::tests::space_drive("/run/media/u/K6C", "/dev/loop0", true)
    };

    ex.open_drive_sheet(dir.path(), read, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.props_child().expect("the sheet").title, "k6c.img Properties");
    assert_eq!(row_value(&ex, "v_free"), format_size(60 << 20));
}

#[test]
fn the_roots_sheet_is_a_drive_sheet_that_walks_nothing() {
    let (mut ctx, mut ex) = crate::tests::window_at(crate::tests::test_ctx(), Place::Computer);

    ex.open_properties(Path::new("/"), "/", "/", &mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_ref().expect("the sheet");
    let page = p.general();
    assert!(page.item("v_fs").is_some() && page.item("v_capacity").is_some());
    assert!(page.item("v_has").is_none(), "no Contains row");
    assert!(matches!(page.control(NAME), Some(Control::Label { .. })));
    assert!(page.item(filesheet::EJECT).is_none(), "no Eject on a fixed disk");
    assert_eq!(p.drive.as_ref().map(|d| d.mount.as_path()), Some(Path::new("/")));
    assert_eq!(p.info.contains, None, "no walk ran");
    assert!(!p.dirty());
}

/// A drive sheet over `volume`, its name field holding the label it opened with.
pub(crate) fn drive_sheet(volume: reprisefs::udisks::Volume, label: &str) -> Props {
    use reprisekit::controls::filesheet::{DRIVE_SHEET_H, DriveFacts, drive_page};
    let mut p = props(info(true));
    let facts = DriveFacts { label: Some(label.into()), ..Default::default() };
    let page = drive_page(&facts, "USB Drive", None);
    p.sheet = PropSheet::new(&["General"], vec![page], (SHEET_W, DRIVE_SHEET_H));
    let drive = reprisefs::places::Drive {
        label: Some(label.into()),
        ..crate::tests::space_drive("/run/media/u/STICK", "/dev/sdz1", true)
    };
    p.caption = drive.name();
    p.drive = Some(drive);
    p.volume = Some(volume.clone());
    p.relabel = Some(volume);
    p.opened_name = label.into();
    p.opened_read_only = reprisekit::controls::filesheet::read_only(p.general());
    p
}

pub(crate) fn type_into(page: &mut reprisekit::controls::form::Form, text: &str) {
    let text = reprisekit::textedit::EditKey::Insert(text.into());
    page.key(reprisekit::controls::form::Key::Edit(text));
}

/// Types `text` into the sheet's name field.
pub(crate) fn type_name(p: &mut Props, text: &str) {
    if let Some(Item { control: Control::Edit { edit, .. }, .. }) =
        p.sheet.open_mut().item_mut(NAME)
    {
        *edit = TextEdit::new(text, false);
    }
}

#[test]
fn a_drive_sheet_moves_its_label_and_never_renames_its_mount() {
    let mut p = drive_sheet(reprisefs::udisks::Volume::default(), "STICK");
    assert_eq!(p.label_move(), None);
    assert!(!p.dirty());

    type_name(&mut p, "PHOTOS");
    assert_eq!(p.label_move().as_deref(), Some("PHOTOS"));
    assert!(p.dirty());
    assert_eq!(p.new_name(), Ok(None), "the mount folder keeps its name");
    p.labelling = true;
    assert_eq!(p.label_move(), None, "nothing to apply while a label is written");
    p.labelling = false;
    p.relabel = None;
    assert_eq!(p.label_move(), None, "a drive that takes no label moves none");
}

#[test]
fn a_label_with_spaces_around_it_opens_clean() {
    let mut p = drive_sheet(reprisefs::udisks::Volume::default(), " data ");
    assert_eq!(p.label_move(), None);
    assert!(!p.dirty());
    type_name(&mut p, "data");
    assert_eq!(p.label_move(), None, "the spaces alone are no change");
}

#[test]
fn at_200_percent_the_general_pages_icon_is_drawn_at_its_grown_size() {
    use reprisekit::controls::filesheet::ICON_PX;
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.file("a.txt", "a");
    let mut ctx = crate::tests::test_ctx();
    ctx.theme = ctx.theme.with_text_size(200);
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
    let p = ex.props.as_ref().expect("the sheet is up");
    let want = ctx.forms().text.icon(ICON_PX) * ctx.icons.scale();
    match p.sheet.pages[0].control("icon") {
        Some(Control::Picture { canvas: Some(c), .. }) => {
            assert_eq!((c.width as i32, c.height as i32), (want, want));
        }
        _ => panic!("the General page shows the file's icon"),
    }
}

#[test]
fn a_broken_links_sheet_marks_its_icon_and_finds_no_target() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("there.txt", "a");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let mut sheet = |name: &str, to: &str| {
        let link = dir.path().join(name);
        std::os::unix::fs::symlink(to, &link).expect("symlink");
        ex.open_properties(&link, name, name, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
        let p = ex.props.take().expect("the sheet is up");
        let icon = |page: usize| match p.sheet.pages[page].control("icon") {
            Some(Control::Picture { canvas: Some(c), .. }) => c.clone(),
            _ => panic!("page {page} shows the link's icon"),
        };
        let kind = p.sheet.pages[1].label("sc_type").unwrap().to_string();
        ([icon(0), icon(1)], kind)
    };
    let ([mut whole, _], kind) = sheet("whole.txt", "there.txt");
    assert_ne!(kind, "Not found");
    let (broken, kind) = sheet("broken.txt", "nowhere.txt");
    assert_eq!(kind, "Not found");
    reprisekit::art::brokenmark::put_on(&mut whole);
    assert!(broken.iter().all(|c| c.pixels == whole.pixels));
}

/// The rows of the choices none of whose items differ.
const NO_ACCESS: usize = 0;
const CAN_OPEN: usize = 1;
const CAN_CHANGE: usize = 2;

fn with_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).expect("chmod");
}

fn mode_of(path: &Path) -> u32 {
    std::fs::metadata(path).expect("stat").mode() & 0o7777
}

/// The sheet of the item at `path`, whose mode it reads.
fn rights_sheet(path: &Path) -> Props {
    let mut p = props(FileInfo {
        read_only: mode_of(path) & 0o200 == 0,
        rights: Rights::read(path),
        ..info(path.is_dir())
    });
    p.start_rights();
    p
}

#[test]
fn the_choices_and_read_only_show_one_truth() {
    use reprisekit::controls::filesheet::set_read_only;
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.file("Budget.txt", "1");
    with_mode(&file, 0o664);
    let shown = |p: &Props| {
        let row = |id| p.general().combo_selected(id).expect("a choice");
        (row(ALLOW_GROUP), row(ALLOW_OTHERS))
    };
    let mut p = rights_sheet(&file);
    assert_eq!(shown(&p), (CAN_CHANGE, CAN_OPEN));
    assert!(!p.follow_rights() && !p.dirty());

    set_read_only(p.general_mut(), CheckState::On);
    assert!(p.follow_rights());
    assert_eq!(shown(&p), (CAN_OPEN, CAN_OPEN));
    let allowed = |p: &Props| p.attrs().allow.map(|a| a.change);
    assert_eq!(allowed(&p), None, "nothing was picked");

    p.general_mut().set_combo(ALLOW_OTHERS, CAN_CHANGE);
    p.follow_rights();
    assert_eq!(p.read_only(), None, "Can open and change clears Read-only");
    assert_eq!(shown(&p), (CAN_CHANGE, CAN_CHANGE));
    let others = |access| Some(Change { others: Some(access), group: None });
    assert_eq!(allowed(&p), others(Access::Change));

    set_read_only(p.general_mut(), CheckState::On);
    p.follow_rights();
    assert_eq!(shown(&p), (CAN_OPEN, CAN_OPEN));
    p.general_mut().set_combo(ALLOW_OTHERS, NO_ACCESS);
    p.follow_rights();
    assert_eq!(p.read_only(), Some(true), "No access leaves Read-only");
    assert_eq!(allowed(&p), others(Access::None));

    with_mode(&file, 0o444);
    let mut locked = rights_sheet(&file);
    locked.general_mut().set_combo(ALLOW_GROUP, CAN_CHANGE);
    locked.follow_rights();
    assert_eq!(locked.read_only(), Some(false));
    locked.general_mut().set_combo(ALLOW_GROUP, CAN_OPEN);
    locked.follow_rights();
    assert_eq!(locked.read_only(), None, "back, it is read-only again");
    assert!(!locked.dirty());
}

#[test]
fn several_items_write_only_the_choice_that_was_made() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let paths = ["a", "b"].map(|n| dir.path().join(n));
    for (path, mode) in paths.iter().zip([0o664, 0o640]) {
        std::fs::write(path, "1").expect("write");
        with_mode(path, mode);
    }
    let rights = paths.each_ref().map(|p| Rights::read(p));
    let mut p = props(FileInfo {
        rights: Rights::shared(rights.iter().map(Option::as_ref)),
        ..info(false)
    });
    p.start_rights();
    let differs = |p: &Props, id| p.general().combo_selected(id) == Some(0);
    assert!(differs(&p, ALLOW_GROUP) && differs(&p, ALLOW_OTHERS));
    assert!(p.general().item(ALLOW_INSIDE).is_none());
    p.general_mut().set_combo(ALLOW_OTHERS, 1 + CAN_OPEN);
    p.follow_rights();
    let moves = p.attrs();
    let change = moves.allow.as_ref().map(|a| (a.change.group, a.change.others));
    assert_eq!(change, Some((None, Some(Access::Open))));
    let w = reprisefs::props::write_set(paths.to_vec(), None, moves, None, false);
    assert!(w.failed.is_empty() && w.allowed.len() == 1, "one had it already");
    assert_eq!(paths.each_ref().map(|p| mode_of(p)), [0o664, 0o644]);
    p.general_mut().set_combo(ALLOW_OTHERS, 0);
    p.follow_rights();
    assert!(p.attrs().allow.is_none(), "the row of what differs changes nothing");
}

#[test]
fn a_folders_choice_goes_to_everything_inside_on_a_job_and_undo_takes_it_back() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.path().join("Reports");
    let file = full.join("2026/plan.txt");
    std::fs::create_dir_all(full.join("2026")).expect("mkdir");
    std::fs::write(&file, "1").expect("write");
    let all = [full.clone(), full.join("2026"), file];
    let modes = || all.each_ref().map(|p| mode_of(p));
    all.iter().for_each(|p| with_mode(p, 0o700));
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&full, "Reports", "Reports", &mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    let live = |p: &Props| {
        let inside = p.general().item(ALLOW_INSIDE).expect("the box");
        matches!(inside.control, Control::Check { enabled: true, .. })
    };
    assert!(!live(p), "nothing is picked for it to take inside");
    p.general_mut().set_combo(ALLOW_OTHERS, CAN_OPEN);
    p.follow_rights();
    assert!(live(p));
    p.general_mut().set_check_state(ALLOW_INSIDE, CheckState::On);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "the box says how far it reaches");
    assert_eq!(modes(), [0o705; 3]);
    assert!(ex.props.is_none());
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Rights));
    ex.reverse_last(false, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(modes(), [0o700; 3]);
}

#[test]
fn every_item_that_kept_its_icon_or_its_name_is_named_in_the_box() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let dirs = ["one", "three", "two"].map(|n| dir.folder(n));
    for d in &dirs[..2] {
        std::os::unix::fs::symlink("elsewhere", d.join(".directory")).expect("symlink");
        // Hidden can't take it.
        dir.file(format!(".{}", d.file_name().unwrap().display()), "x");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_paths_properties(&dirs, &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.icon_chosen(Some("folder-music".into()), &mut ctx);
    ex.props.as_mut().unwrap().sheet.open_mut().set_check_state(HIDDEN, CheckState::On);
    send_inside(&mut ex, propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none());
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("a box names them");
    };
    let lines: Vec<_> = text.lines().collect();
    let [one, three, hidden @ ..] = &lines[..] else {
        panic!("{text}");
    };
    assert_eq!(*one, "Cannot change one: its .directory file is a link.");
    assert_eq!(*three, "Cannot change three: its .directory file is a link.");
    assert_eq!(hidden.len(), 2, "{text}");
    assert!(
        hidden[0].starts_with("Cannot change one: ")
            && hidden[1].starts_with("Cannot change three: ")
    );
    let moved = dir.path().join(".two");
    assert_eq!(reprisefs::meta::folder_icon(&moved).as_deref(), Some("folder-music"));
}

#[test]
fn a_folders_new_icon_waits_for_the_question_which_an_empty_folder_does_not_bring() {
    let icon = |d: &Path| reprisefs::meta::folder_icon(d);
    for (names, full) in [(&["one"][..], true), (&["one"], false), (&["one", "two"], true)] {
        let dir = tempfile::tempdir().expect("a temp dir");
        let dirs: Vec<_> = names.iter().map(|n| dir.folder(n)).collect();
        for d in dirs.iter().filter(|_| full) {
            d.file("in.txt", "x");
        }
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.open_paths_properties(&dirs, &mut ctx);
        ex.finish_puts(&mut ctx);
        ex.icon_chosen(Some("folder-music".into()), &mut ctx);
        let backup = |ex: &mut crate::Explorer| {
            ex.props.as_mut().unwrap().adv = Some([CheckState::Off, CheckState::On]);
        };
        backup(&mut ex);
        ex.props_outcome(propsheet::Event::Apply, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(ex.dialog().is_some(), full, "{names:?}");
        if full {
            ex.dialog_event(repriseapp::Event::CloseRequest, &mut ctx);
            ex.finish_puts(&mut ctx);
            assert!(dirs.iter().all(|d| !d.join(".directory").exists()), "{names:?}");
            backup(&mut ex);
            send_inside(&mut ex, propsheet::Event::Apply, &mut ctx);
            assert!(!ex.props.as_ref().unwrap().dirty(), "{names:?}");
            ex.finish_puts(&mut ctx);
        }
        for d in &dirs {
            assert_eq!(icon(d).as_deref(), Some("folder-music"), "{names:?}");
            assert_eq!(reprisefs::meta::robots(d, reprisefs::meta::BACKUP), Some(false));
        }
    }
}

#[test]
fn a_sheet_keeps_what_apply_sent_inside_until_the_job_has_written_it_or_was_cancelled() {
    for cancelled in [false, true] {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (full, ahead) = (dir.folder("Reports"), dir.folder("ahead"));
        let file = full.file("a.txt", "a");
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.open_properties(&full, "Reports", "Reports", &mut ctx);
        ex.finish_puts(&mut ctx);
        // Nothing behind it starts before a wake takes its end.
        let ahead = Inside::of(&ahead, &RO_FALSE, None).expect("a folder");
        ex.remove(crate::removing::PendingRemoval::attrs(vec![ahead], String::new()), &ctx);
        ex.props.as_mut().unwrap().sheet.open_mut().set_check(READ_ONLY, true);
        send_inside(&mut ex, propsheet::Event::Apply, &mut ctx);
        assert_eq!(ex.remove_queue.len(), 1);
        assert_ne!(mode_of(&file) & 0o200, 0);
        let p = ex.props.as_ref().expect("Apply keeps the sheet");
        assert_eq!(filesheet::read_only(p.general()), CheckState::On);
        assert!(!p.dirty() && !p.info.read_only);
        if cancelled {
            ex.cancel_removals(&mut ctx);
        }
        ex.finish_puts(&mut ctx);
        let locked = [&full, &file].map(|p| mode_of(p) & 0o222 == 0);
        for p in [&full, &file] {
            with_mode(p, 0o755);
        }
        assert_eq!(locked, [!cancelled; 2]);
        let p = ex.props.as_ref().expect("the sheet");
        assert_eq!(filesheet::read_only(p.general()), CheckState::Mixed, "read again");
        assert_eq!(p.info.read_only, !cancelled);
    }
}

#[test]
fn undo_of_a_folders_own_rights_takes_back_its_read_only_that_went_inside_too() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.folder("Reports");
    let file = full.file("a.txt", "a");
    for p in [&full, &file] {
        with_mode(p, 0o700);
    }
    let modes = || [&full, &file].map(|p| mode_of(p));
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&full, "Reports", "Reports", &mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.general_mut().set_combo(ALLOW_OTHERS, CAN_OPEN);
    p.follow_rights();
    p.general_mut().set_check_state(READ_ONLY, CheckState::On);
    p.follow_rights();
    send_inside(&mut ex, propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none() && ex.props.is_none());
    assert_eq!(modes(), [0o505, 0o500]);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Rights));
    ex.reverse_last(false, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert_eq!(modes(), [0o700, 0o500]);
}

#[test]
fn a_file_that_took_the_name_while_the_sheet_was_up_gets_no_choice() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (plan, diary) = (dir.path().join("plan.txt"), dir.path().join("diary.txt"));
    for path in [&plan, &diary] {
        std::fs::write(path, "1").expect("write");
        with_mode(path, 0o600);
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&plan, "plan.txt", "plan.txt", &mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.general_mut().set_combo(ALLOW_OTHERS, CAN_OPEN);
    p.follow_rights();
    std::fs::rename(&diary, &plan).expect("rename");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(mode_of(&plan), 0o600);
    let Some(crate::dialogs::Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("a box says why");
    };
    assert_eq!(*text, "Cannot change plan.txt: another item has this name now");
    let p = ex.props.as_ref().expect("the sheet, read again");
    assert_eq!(p.general().combo_selected(ALLOW_OTHERS), Some(NO_ACCESS));
}

#[test]
fn a_choice_reaches_the_item_whose_icon_or_title_the_same_ok_wrote_on_an_overlay() {
    if !reprisebus::testsession::alone_with_mounts() {
        return;
    }
    let dir = tempfile::tempdir().expect("a temp dir");
    let mount = |args: &[&str], at: &Path| {
        let done = std::process::Command::new("mount").arg("-t").args(args).arg(at).status();
        assert!(done.expect("mount runs").success(), "{args:?}");
    };
    // The temp folder of a container is an overlay, which cannot be the upper one of another.
    mount(&["tmpfs", "none"], dir.path());
    let [low, up, work] = ["low", "up", "work"].map(|n| dir.folder(n));
    ["one", "two", "three"].iter().for_each(|n| with_mode(&low.folder(n), 0o700));
    with_mode(&low.file("plan.txt", "1"), 0o700);
    let [l, u, w] = [&low, &up, &work].map(|p| p.display());
    let options = format!("lowerdir={l},upperdir={u},workdir={w}");
    mount(&["overlay", "overlay", "-o", &options], &low);
    for names in [&["one"][..], &["two", "three"], &["plan.txt"]] {
        let paths: Vec<_> = names.iter().map(|n| low.join(n)).collect();
        let (mut ctx, mut ex) = folder_window(&low);
        ex.open_paths_properties(&paths, &mut ctx);
        ex.finish_puts(&mut ctx);
        if paths[0].is_dir() {
            ex.icon_chosen(Some("folder-music".into()), &mut ctx);
        } else {
            let page = &mut ex.props.as_mut().expect("the sheet").sheet.pages[1];
            page.focus_id(SUMMARY_IDS[0]);
            type_into(page, "Plan");
        }
        let p = ex.props.as_mut().expect("the sheet");
        p.general_mut().set_combo(ALLOW_OTHERS, CAN_OPEN);
        p.follow_rights();
        ex.props_outcome(propsheet::Event::Ok, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert!(ex.dialog().is_none(), "{names:?}");
        assert!(paths.iter().all(|p| mode_of(p) == 0o705), "{names:?}");
    }
}

#[test]
fn cancel_ends_a_change_of_several_items_and_undo_takes_back_what_it_wrote() {
    use crate::copydlg::REMOVE;
    use reprisebus::testsession::{StoppedMount, alone_with_mounts};
    use reprisekit::controls::copyprogress::{Phase, SHOW_AFTER};
    if !alone_with_mounts() {
        return;
    }
    let dir = tempfile::tempdir().expect("a temp dir");
    let nas = dir.folder("nas");
    let paths = [dir.file("a.txt", "a"), nas.file("b.txt", "b"), dir.file("c.txt", "c")];
    paths.iter().for_each(|p| with_mode(p, 0o600));
    let modes = || paths.each_ref().map(|p| mode_of(p));
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_paths_properties(&paths, &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.watch = None;
    let p = ex.props.as_mut().expect("the sheet");
    p.general_mut().set_combo(ALLOW_OTHERS, CAN_OPEN);
    p.follow_rights();
    let moves = Moves { attrs: p.attrs(), ..Moves::default() };
    let form = attr_form(&moves.attrs, None, FOLDER);
    let set = Some(paths.to_vec());
    let held = crate::tests::Held::reads(&mut ex);
    ex.attrs_confirmed(AttrConfirm { set, moves, close: true, form }, &mut ctx);
    let mount = StoppedMount::over(&nas);
    held.let_go(&mut ex);

    let look = ex.acting[0].progress.as_mut().expect("its progress");
    look.started -= SHOW_AFTER;
    let meter = look.meter.clone();
    reprisebus::testbus::until("the share holds the second", || meter.snapshot().items == 2);
    ex.show_progress_dialogs();
    assert!(ex.children().iter().any(|c| c.id == REMOVE));
    assert_eq!(ex.parent_of(REMOVE), PROPS, "the keyboard goes back to the sheet");
    let shown = meter.snapshot();
    assert_eq!((shown.phase, shown.total_items), (Phase::Copying, 3));
    ex.event(REMOVE, repriseapp::Event::CloseRequest, &mut ctx);
    assert!(ex.busy(), "what it wrote is still to be told");
    drop(mount);
    ex.finish_puts(&mut ctx);
    assert_eq!(modes(), [0o604, 0o600, 0o600]);
    let Some(Dialog::Message { text, .. }) = ex.dialog() else { panic!("a box") };
    assert!(text.starts_with("Cannot change b.txt: "), "{text}");
    assert!(text.contains("It reached 2 items, which stay changed."), "{text}");
    ex.dismiss_up(&mut ctx);
    ex.reverse_last(false, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(modes(), [0o600; 3]);
}

#[test]
fn the_window_of_a_sheet_read_again_waits_for_the_box_over_the_sheet() {
    use crate::copydlg::PROPERTIES;
    let dir = tempfile::tempdir().expect("a temp dir");
    let paths = [dir.file("a.txt", "a"), dir.file("b.txt", "b")];
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_paths_properties(&paths, &mut ctx);
    ex.finish_puts(&mut ctx);
    let sheet = ex.props.as_ref().expect("the sheet").id;
    ex.message_over(Some(sheet), "Properties", "It reached 1 item.", &mut ctx);
    let held = crate::tests::Held::reads(&mut ex);
    ex.insides_written(&paths, &mut ctx);
    let look = ex.acting[0].progress.as_mut().expect("its progress");
    look.started -= reprisekit::controls::copyprogress::SHOW_AFTER;
    let up = |ex: &crate::Explorer| ex.children().iter().any(|c| c.id == PROPERTIES);
    ex.show_progress_dialogs();
    assert!(!up(&ex), "it would cover the box");
    ex.dismiss_up(&mut ctx);
    assert!(up(&ex));
    held.let_go(&mut ex);
    ex.finish_puts(&mut ctx);
}

#[test]
fn what_a_change_of_everything_inside_left_is_told_over_the_sheet_that_asked() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.folder("Reports");
    let file = full.file("a.txt", "a");
    with_mode(&file, 0o600);
    std::fs::hard_link(&file, dir.path().join("again.txt")).expect("a second name");
    with_mode(&full, 0o770);
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.open_properties(&full, "Reports", "Reports", &mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.general_mut().set_combo(ALLOW_OTHERS, CAN_OPEN);
    p.follow_rights();
    p.general_mut().set_check_state(ALLOW_INSIDE, CheckState::On);
    ex.props_outcome(propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Message { title, .. }) = ex.dialog() else { panic!("a box") };
    assert_eq!(title, "Some Items Keep Their Permissions");
    assert_eq!(ex.parent_of(ex.dialog_win()), PROPS);
}

#[test]
fn a_change_undo_has_no_room_for_asks_first_and_then_goes_without() {
    use reprisekit::controls::dlgtemplate;
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.folder("Reports");
    full.file("plan.txt", "1");
    let modes = || [&full, &full.join("plan.txt")].map(|p| mode_of(p));
    with_mode(&full, 0o700);
    with_mode(&full.join("plan.txt"), 0o600);
    let (mut ctx, mut ex) = folder_window(dir.path());
    let change = Change { others: Some(Access::Open), group: None };
    let ask = |ex: &mut crate::Explorer, ctx: &mut repriseapp::Ctx, button: usize| {
        let rights = Rights::read(&full).expect("rights");
        let picked = rights.choices().expect("choices").picked(change, true);
        let room = Some(reprisefs::rights::Room::of(10));
        let paths = vec![full.clone()];
        let job = crate::removing::PendingRemoval::allow(paths, picked, room, "here".into());
        ex.remove(job, ctx);
        ex.finish_puts(ctx);
        let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
            panic!("a question");
        };
        assert_eq!(c.default_button(), 1, "No");
        assert_eq!(modes(), [0o700, 0o600]);
        ex.dialog_outcome(form::Event::Pressed(dlgtemplate::BUTTON_IDS[button]), ctx);
        ex.finish_puts(ctx);
        assert!(ex.dialog().is_none());
    };
    ask(&mut ex, &mut ctx, 1);
    assert_eq!(modes(), [0o700, 0o600]);
    ask(&mut ex, &mut ctx, 0);
    assert_eq!(modes(), [0o705, 0o604]);
    assert_eq!(ex.undo, None);

    // Its folder window closed while it counted.
    with_mode(&full, 0o700);
    let rights = Rights::read(&full).expect("rights");
    let picked = rights.choices().expect("choices").picked(change, true);
    let room = Some(reprisefs::rights::Room::of(10));
    let job = crate::removing::PendingRemoval::allow(vec![full.clone()], picked, room, "".into());
    ex.remove(job, &ctx);
    assert!(!ex.close(&mut ctx).quit);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert!(!ex.closed_out(&mut ctx).quit, "the question stays up");
    ex.dialog_outcome(form::Event::Pressed(dlgtemplate::BUTTON_IDS[0]), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(mode_of(&full), 0o705);
    assert!(ex.closed_out(&mut ctx).quit);
}

#[test]
fn a_choice_that_opens_the_home_folder_says_what_others_can_then_open() {
    // The test session's own.
    let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("a home folder"));
    let mut p = rights_sheet(&home);
    let lines = |p: &Props| p.general().lines("v_folder").unwrap().len();
    assert_eq!(lines(&p), 1);
    let rows = p.general().combo(ALLOW_OTHERS).unwrap().items.len();
    assert_eq!(rows, 2, "others can't get to change the home folder itself");
    for (row, want) in [(NO_ACCESS, 1), (CAN_OPEN, 2)] {
        p.general_mut().set_combo(ALLOW_OTHERS, row);
        p.follow_rights();
        assert_eq!(lines(&p), want);
        assert_eq!(p.general().combo_selected(ALLOW_OTHERS), Some(row));
    }
}

#[test]
fn a_folder_opened_some_other_way_passes_its_choice_on_once_that_is_picked_again() {
    let dir = tempfile::tempdir().expect("a temp dir");
    with_mode(dir.path(), 0o757);
    let p = rights_sheet(dir.path());
    let choices = p.info.rights.as_ref().and_then(Rights::choices);
    if !choices.expect("choices").renews(1, Access::Change) {
        eprintln!("SKIPPED: no default ACLs, or a umask that gives as much");
        return;
    }
    let mut p = p;
    p.general_mut().set_combo(ALLOW_OTHERS, CAN_OPEN);
    p.follow_rights();
    p.general_mut().set_combo(ALLOW_OTHERS, CAN_CHANGE);
    p.follow_rights();
    let moves = p.attrs();
    assert!(moves.allow.is_some(), "the shown choice, picked again");
    reprisefs::props::write_item(dir.path(), &moves, None).expect("written");
    dir.file("list", "milk");
    assert_eq!(mode_of(&dir.path().join("list")) & 0o007, 0o006);
}
