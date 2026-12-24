//! The Properties sheet's model: the rows a file and a folder get, their
//! geometry, what Apply writes, and the writes on a temporary folder.

use super::*;
use reprisekit::controls::filesheet::{ATTR_ONLY, ATTR_TREE, HIDDEN, NAME, attr_labels};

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
use reprisekit::controls::form::Item;
use reprisekit::raster::Canvas;
use reprisekit::textedit::TextEdit;
use reprisekit::theme::{FontConfig, TextUnits, Theme};
use std::path::PathBuf;

fn text() -> TextRenderer {
    TextRenderer::load(&FontConfig::default())
}

fn px() -> u32 {
    Theme::default().fonts.size_px
}

fn info(is_dir: bool) -> FileInfo {
    FileInfo {
        name: "New Text Document".into(),
        hidden_ext: ".zip".into(),
        path: PathBuf::from("/home/user/Desktop/New Text Document.zip"),
        is_dir,
        links_folder: false,
        type_name: if is_dir {
            "File Folder".into()
        } else {
            "Compressed (zipped) Folder".into()
        },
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
        describing: None,
        rights: None,
        taken: None,
        camera: None,
    }
}

fn labels(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|r| match r {
            Row::Header | Row::Count { .. } => "<header>".to_string(),
            Row::Separator => "---".to_string(),
            Row::Pair { label, .. } => (*label).to_string(),
            Row::OpensWith { .. } => "Opens with:".to_string(),
            Row::Rights(_) => "Owner:".to_string(),
            Row::Attributes { .. } => "Attributes:".to_string(),
        })
        .collect()
}

/// A file: icon and name, Type of file, Opens with, Location / Size / Size
/// on disk, the three times, Attributes, with separators between groups.
#[test]
fn a_files_rows_run_from_header_to_attributes() {
    let rows = rows(&info(false), true);
    assert_eq!(
        labels(&rows),
        [
            "<header>",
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
    assert!(matches!(
        rows.last(),
        Some(Row::Attributes {
            subject: filesheet::Subject::File,
            ..
        })
    ));
}

#[test]
fn a_file_without_times_leaves_modified_and_accessed_blank() {
    let mut i = info(false);
    (i.modified, i.accessed) = (None, None);
    let f = crate::props_dialog::facts(&i, true);
    assert_eq!((f.modified.as_str(), f.accessed.as_str()), ("", ""));
    assert!(
        !crate::props_dialog::facts(&info(false), true)
            .modified
            .is_empty()
    );
}

/// A folder: no Opens with, no separator between Type and Location, Contains
/// after the sizes, Created alone, the two attribute boxes stacked.
#[test]
fn a_folders_rows_drop_the_program_and_the_two_other_times() {
    let rows = rows(&info(true), true);
    assert_eq!(
        labels(&rows),
        [
            "<header>",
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
    assert!(matches!(
        rows.last(),
        Some(Row::Attributes {
            subject: filesheet::Subject::Folder,
            ..
        })
    ));
    let contains = rows.iter().find_map(|r| match r {
        Row::Pair { label, value, .. } if *label == "Contains:" => Some(value.clone()),
        _ => None,
    });
    assert_eq!(contains.as_deref(), Some("0 Files, 1 Folder"));
}

#[test]
fn a_folder_that_may_not_be_opened_has_no_size_and_says_access_is_denied() {
    let mut i = info(true);
    i.add_totals(reprisefs::props::FolderTotals {
        denied: true,
        ..Default::default()
    });
    let f = crate::props_dialog::facts(&i, true);
    assert_eq!(
        (f.size.as_str(), f.on_disk.as_str()),
        ("Not known", "Not known")
    );
    assert_eq!(f.contains.as_deref(), Some("Access is denied"));
}

/// Size on disk is the blocks the file takes, formatted like Size: a 4,096 byte file reads "4.00 KB (4,096 bytes)".
#[test]
fn size_on_disk_reads_like_size() {
    let rows = rows(&info(false), true);
    let disk = rows.iter().find_map(|r| match r {
        Row::Pair { label, value, .. } if *label == "Size on disk:" => Some(value.clone()),
        _ => None,
    });
    assert_eq!(disk.as_deref(), Some("4.00 KB (4,096 bytes)"));
    let size = rows.iter().find_map(|r| match r {
        Row::Pair { label, value, .. } if *label == "Size:" => Some(value.clone()),
        _ => None,
    });
    assert_eq!(size.as_deref(), Some("140 bytes"));
}

#[test]
fn a_folder_counted_part_way_reads_at_least() {
    let mut f = info(true);
    f.contains = Some((49_999, 1));
    f.partial = true;
    let rows = rows(&f, true);
    let value = |want: &str| {
        rows.iter().find_map(|r| match r {
            Row::Pair { label, value, .. } if *label == want => Some(value.clone()),
            _ => None,
        })
    };
    assert_eq!(
        value("Contains:").as_deref(),
        Some("At least 49999 Files, 1 Folder")
    );
    assert_eq!(value("Size:").as_deref(), Some("At least 140 bytes"));
}

/// A file system with no birth time drops the Created row rather than showing the modification time twice.
#[test]
fn no_birth_time_drops_the_created_row() {
    let mut f = info(false);
    f.created = None;
    assert!(!labels(&rows(&f, true)).contains(&"Created:".to_string()));
}

fn props(info: FileInfo) -> Props {
    let rows = rows(&info, true);
    let name = info.name.clone();
    let (page, height) = general_page(&rows, &name, None, None);
    let sheet = PropSheet::new(&["General"], vec![page], (SHEET_W, height));
    Props {
        caption: name.clone(),
        opened_read_only: reprisekit::controls::filesheet::read_only(sheet.open()),
        opened_name: name,
        restore: None,
        drive: None,
        relabel: None,
        volume: None,
        labelling: false,
        set: None,
        robots: None,
        adv: None,
        summary: None,
        own_icon: None,
        icon_chosen: None,
        picture_chosen: None,
        picks: Default::default(),
        checksums: Default::default(),
        walk: Default::default(),
        names: Default::default(),
        asked: Default::default(),
        opened: 0,
        info,
        sheet,
    }
}

/// Which place gets a sheet with nothing selected, and its name field and
/// caption. Documents, Home and the Desktop wear their shell names while the
/// field keeps the real directory's, so OK can't rename `$HOME` to a label;
/// Computer and the Recycle Bin have no sheet.
#[test]
fn a_places_own_sheet_is_titled_by_its_shell_name_or_refused() {
    use crate::place::Place;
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
        let real = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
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
    assert!(ex.props.is_none(), "Computer opened a sheet anyway");
}

fn row_value(ex: &crate::Explorer, id: &str) -> String {
    match ex
        .props
        .as_ref()
        .and_then(|p| p.sheet.open().item(id))
        .map(|i| &i.control)
    {
        Some(Control::Label { text, .. }) => text.clone(),
        _ => String::new(),
    }
}

#[test]
fn a_sheet_goes_up_with_numbers_and_the_names_take_their_places() {
    use reprisefs::rights::{Account, name_within};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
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

/// A folder's sheet opens before its walk: Size, Size on disk and Contains
/// read "Calculating..." until the totals land, and the page keeps its height.
#[test]
fn a_folders_totals_arrive_after_the_sheet_opens() {
    use crate::place::Place;
    use reprisefs::props::{format_contains, format_size};
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(sub.join("inner")).expect("mkdir");
    std::fs::write(sub.join("inner/a.txt"), "hello").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);

    ex.open_properties(&sub, "sub", "sub", &mut ctx);
    let size = ex.props.as_ref().expect("the sheet").size();
    for id in ["v_size", "v_disk", "v_has"] {
        assert_eq!(
            row_value(&ex, id),
            filesheet::calculating(),
            "{id} before the walk"
        );
    }

    ex.finish_puts(&mut ctx);
    assert_eq!(row_value(&ex, "v_has"), format_contains(1, 1, false));
    assert_eq!(row_value(&ex, "v_size"), format_size(5));
    assert_eq!(ex.props.as_ref().map(|p| p.size()), Some(size));
    assert_eq!(
        ex.props.as_ref().and_then(|p| p.info.contains),
        Some((1, 1))
    );
}

/// OK on Confirm Attribute Changes with the tree radio picked writes the tree; the sheet closes when it is done.
#[test]
fn the_tree_attribute_write_reaches_the_subfolders_and_closes_the_sheet() {
    use crate::place::Place;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.path().join("Reports");
    std::fs::create_dir_all(full.join("2026")).expect("mkdir");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&full, "Reports", "Reports", &mut ctx);
    ex.finish_puts(&mut ctx);

    let form = attr_form(
        &RO_TRUE,
        None,
        FOLDER,
        &ex.dialog_text,
        ex.dialog_px,
        TextUnits::ONE,
    );
    assert!(attr_tree_picked(&form));
    let a = AttrConfirm {
        set: None,
        new_name: None,
        attrs: RO_TRUE,
        hidden: None,
        close: true,
        form,
    };
    ex.attrs_confirmed(a, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        ex.props.is_none(),
        "OK closes the sheet once the write is done"
    );
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode();
    assert_eq!(
        mode(&full.join("2026")) & 0o222,
        0,
        "the subfolder is read-only"
    );
    for p in [full.join("2026"), full.clone()] {
        std::fs::set_permissions(&p, PermissionsExt::from_mode(0o755)).expect("chmod back");
    }
}

/// A folder's Hidden asks how far it reaches before anything is written.
/// Its close box writes nothing and clears the box; OK with the tree picked puts the
/// folder's dot on and lists its contents in `.hidden` files, leaving a `.git`
/// alone. Unhiding the tree takes the lists off and renames no dotfile.
#[test]
fn a_folders_hidden_asks_first_and_lists_its_tree() {
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.path().join("Reports");
    std::fs::create_dir_all(full.join("sub")).expect("mkdir");
    std::fs::create_dir_all(full.join(".git")).expect("mkdir");
    std::fs::write(full.join("a.txt"), "a").expect("write");
    std::fs::write(full.join(".git").join("HEAD"), "ref").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let tick = |ex: &mut crate::Explorer, on: bool, ctx: &mut repriseapp::Ctx| {
        let p = ex.props.as_mut().expect("the sheet");
        p.sheet.open_mut().set_check(HIDDEN, on);
        ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, ctx);
    };
    let label = |ex: &crate::Explorer| match ex.dialog() {
        Some(crate::dialogs::Dialog::AttrConfirm(a)) => match a.form.item("attr_verb") {
            Some(Item {
                control: Control::Label { text, .. },
                ..
            }) => text.clone(),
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
    assert!(ex.dialog().is_none(), "the close box closes the question");
    assert!(!filesheet::hidden(ex.props.as_ref().unwrap().sheet.open()));

    tick(&mut ex, true, &mut ctx);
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
    assert!(
        full.join(".git").join("HEAD").exists(),
        "the dotfile keeps its name"
    );
}

/// Read-only and Hidden together on a folder applied down its tree both
/// land: the `.hidden` lists go in before the folders lose their write bits.
/// Unhiding that read-only tree can't take its lists off: the error box says
/// so over the sheet, read again under the name the folder took.
#[test]
fn read_only_and_hidden_land_together_down_a_tree() {
    use crate::place::Place;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.path().join("Reports");
    std::fs::create_dir_all(full.join("sub")).expect("mkdir");
    std::fs::write(full.join("sub").join("a.txt"), "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let confirm = |ex: &mut crate::Explorer, ctx: &mut repriseapp::Ctx| {
        ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, ctx);
        let Some(crate::dialogs::Dialog::AttrConfirm(a)) = ex.take_up() else {
            panic!("Confirm Attribute Changes is up");
        };
        assert!(attr_tree_picked(&a.form));
        ex.attrs_confirmed(a, ctx);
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
    ex.props
        .as_mut()
        .expect("the sheet")
        .sheet
        .open_mut()
        .set_check(HIDDEN, false);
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
    let sheet = ex
        .props
        .as_ref()
        .expect("the sheet stays open under the box");
    assert_eq!(sheet.info.path, full, "the sheet reads the folder again");
}

/// A name the folder already holds is refused with the taken wording; neither file moves.
#[test]
fn the_sheets_rename_refuses_a_taken_name() {
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, "notes").expect("write");
    std::fs::write(dir.path().join("report.txt"), "report").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&notes, "notes", "notes", &mut ctx);
    if let Some(Item {
        control: Control::Edit { edit, .. },
        ..
    }) = ex
        .props
        .as_mut()
        .expect("the sheet")
        .sheet
        .open_mut()
        .item_mut(NAME)
    {
        *edit = TextEdit::new("report", false);
    }
    ex.props_event(
        repriseapp::Event::Key(repriseapp::KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        }),
        &mut ctx,
    );

    match ex.dialog() {
        Some(crate::dialogs::Dialog::Message { text, .. }) => {
            assert_eq!(*text, reprisefs::names::taken_text("notes.txt"));
        }
        _ => panic!("a refusal box is up"),
    }
    assert!(ex.props.is_some(), "the sheet stays up");
    assert_eq!(
        std::fs::read_to_string(&notes).ok().as_deref(),
        Some("notes")
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("report.txt"))
            .ok()
            .as_deref(),
        Some("report")
    );
}

#[test]
fn the_sheets_rename_keeps_a_files_type() {
    use crate::place::Place;
    use reprisekit::controls::propsheet::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    let desk = dir.path().join("Desk 1.jpg");
    std::fs::write(&desk, "desk").expect("write");
    let mut ctx = crate::tests::test_ctx();
    // The sheet of a desktop file: the window behind it lists another place.
    let mut ex = crate::tests::test_explorer(Place::Computer, &mut ctx);
    ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse([
        "50:image/jpeg:*.jpg\n50:text/plain:*.txt\n",
    ]));
    let typed = |ex: &mut crate::Explorer, name: &str, press: Event, ctx: &mut repriseapp::Ctx| {
        let sheet = &mut ex.props.as_mut().expect("the sheet").sheet;
        match &mut sheet.open_mut().item_mut(NAME).expect("Name").control {
            reprisekit::controls::form::Control::Edit { edit, .. } => {
                *edit = TextEdit::new(name, false);
            }
            _ => panic!("Name is a field"),
        }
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
    let list = dir.path().join("list.txt");
    std::fs::write(&list, "list").expect("write");
    let link = dir.path().join("node.js");
    std::os::unix::fs::symlink(dir.path(), &link).expect("symlink");
    let globs = reprisefs::apps::MimeDb::parse(["50:text/plain:*.txt\n50:text/javascript:*.js\n"]);
    let name = |path: &Path, typed: &str, hidden: bool| {
        let shown = path.file_name().expect("a name").to_string_lossy();
        let info = reprisefs::props::glance_in(path, &shown, &[], &globs, None).expect("read");
        let mut p = props(info);
        let general = p.general_mut();
        match &mut general.item_mut(NAME).expect("Name").control {
            reprisekit::controls::form::Control::Edit { edit, .. } => {
                *edit = TextEdit::new(typed, false);
            }
            _ => panic!("Name is a field"),
        }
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
    match &mut sheet.open_mut().item_mut(NAME).expect("Name").control {
        reprisekit::controls::form::Control::Edit { edit, .. } => {
            *edit = TextEdit::new("z.txt", false);
        }
        _ => panic!("Name is a field"),
    }
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.selection_paths(), [dir.path().join("z.txt")]);
}

/// Renaming the shown folder through its own sheet puts the new path in its history slot, so Back
/// then Forward lands on it.
#[test]
fn the_shown_folder_renamed_through_its_sheet_keeps_its_place_in_the_history() {
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("Reports")).expect("mkdir");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.go(Place::Folder(dir.path().join("Reports")), &mut ctx);
    ex.properties(&mut ctx);
    ex.finish_puts(&mut ctx);
    if let Some(Item {
        control: Control::Edit { edit, .. },
        ..
    }) = ex
        .props
        .as_mut()
        .expect("the sheet")
        .sheet
        .open_mut()
        .item_mut(NAME)
    {
        *edit = TextEdit::new("Done", false);
    }
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    let done = Place::Folder(dir.path().join("Done"));
    assert_eq!(ex.place, done);
    ex.run(crate::commands::Command::Back, &mut ctx);
    ex.run(crate::commands::Command::Forward, &mut ctx);
    assert_eq!(ex.place, done, "Forward lands on the new name");
}

/// A folder renamed through the sheet's OK relabels its row in the Folders
/// tree, as the in-place rename does (both use `Explorer::follow_rename`).
#[test]
fn the_sheets_rename_relabels_a_folders_row_in_the_tree() {
    use crate::place::Place;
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

    let i = ex
        .items
        .iter()
        .position(|it| it.name == "sub")
        .expect("sub");
    ex.sv.selection.set_only(Some(i));
    ex.properties(&mut ctx);
    assert_eq!(
        ex.props.as_ref().map(|p| p.title()),
        Some("sub Properties".to_string())
    );
    // Type the new name and press Enter, the sheet's OK.
    if let Some(Item {
        control: Control::Edit { edit, .. },
        ..
    }) = ex
        .props
        .as_mut()
        .expect("the sheet")
        .sheet
        .open_mut()
        .item_mut(NAME)
    {
        *edit = TextEdit::new("renamed", false);
    }
    ex.props_event(
        repriseapp::Event::Key(repriseapp::KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        }),
        &mut ctx,
    );

    assert!(
        dir.path().join("renamed").is_dir(),
        "the rename was written"
    );
    assert!(ex.props.is_none(), "OK closes the sheet");
    let node = ex.tree_path_of(&here).expect("this folder's node");
    assert_eq!(labels(&ex, &node), ["renamed"], "the row follows the name");
    let mut child = node.clone();
    child.push(0);
    assert_eq!(
        ex.place_of(&child),
        Some(Place::Folder(dir.path().join("renamed")))
    );
}

/// Apply lights when the name or Read-only box differs from the file, and
/// goes out when undone. An emptied name is not a change.
#[test]
fn apply_follows_the_name_and_the_read_only_box() {
    let mut p = props(info(false));
    assert!(!p.dirty());
    assert_eq!(p.name(), "New Text Document");
    let set_name = |p: &mut Props, s: &str| {
        if let Some(Item {
            control: Control::Edit { edit, .. },
            ..
        }) = p.sheet.open_mut().item_mut(NAME)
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

    if let Some(Item {
        control: Control::Check { checked, .. },
        ..
    }) = p.sheet.open_mut().item_mut(READ_ONLY)
    {
        *checked = true;
    }
    assert!(p.dirty());
    assert_eq!(p.read_only(), Some(true));
    assert_eq!(p.title(), "New Text Document Properties");
}

/// The Executable box writes the execute bit when it moves off the file's; a folder's is greyed.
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
        folder.general().item(EXECUTABLE).map(|i| &i.control),
        Some(Control::Check {
            enabled: false,
            checked: false,
            ..
        })
    ));
}

/// Ticking Hidden asks for the dotted name; a folder's Read-only writes nothing until it leaves the indeterminate state.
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
    assert_eq!(
        p.read_only(),
        Some(false),
        "off is a change from indeterminate"
    );
}

/// The confirm box a folder's attributes raise: verb, question and the radio pair with "subfolders and files" picked.
#[test]
fn the_attribute_question_names_the_change_and_the_scope() {
    let f = attr_form(&RO_TRUE, None, FOLDER, &text(), px(), TextUnits::ONE);
    let label_of = |id: &str| match f.item(id).map(|i| &i.control) {
        Some(Control::Label { text, .. }) => text.clone(),
        Some(Control::Radio { label, .. }) => label.clone(),
        _ => String::new(),
    };
    assert_eq!(
        label_of("attr_intro"),
        "You have chosen to make the following attribute changes:"
    );
    assert_eq!(label_of("attr_verb"), "set read-only");
    assert_eq!(label_of(ATTR_TREE), attr_labels()[1]);
    assert_eq!(label_of(ATTR_ONLY), attr_labels()[0]);
    assert!(attr_tree_picked(&f), "opens on the tree radio");
    assert_eq!(
        attr_form(&RO_FALSE, None, FOLDER, &text(), px(), TextUnits::ONE)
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

/// Writes `target/props-file.png` and `target/props-folder.png` for a visual check.
#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_the_sheets() {
    let theme = Theme {
        access_keys: true,
        ..Theme::default()
    };
    let t = text();
    for (dir, out) in [(false, "props-file.png"), (true, "props-folder.png")] {
        let mut info = info(dir);
        info.name = if dir { "New Folder".into() } else { info.name };
        let mut p = props(info);
        p.sheet.set_apply_enabled(false);
        let (w, h) = p.sheet.size;
        let mut c = Canvas::new(w as u32, h as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        reprisekit::controls::propsheet::draw(&mut c, &t, &theme.paint(), &p.sheet, true, px());
        reprisekit::raster::write_preview(&c, out);
    }
}

/// OK writes the new name (its verdict rule, with the extension the icon hides put back) and the Read-only bit.
#[test]
fn the_sheets_writes_land_on_disk() {
    use std::os::unix::fs::PermissionsExt;
    let base = std::env::temp_dir().join(format!("explorer-props-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let file = base.join("notes.txt");
    std::fs::write(&file, "hello").unwrap();
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o644)).unwrap();

    let info = reprisefs::props::inspect(&file, "notes", &[]).unwrap();
    assert_eq!(info.hidden_ext, ".txt");
    let old = format!("{}{}", info.name, info.hidden_ext);
    let wanted = format!("{}{}", "report", info.hidden_ext);
    assert_eq!(
        reprisefs::names::verdict(&old, &wanted, &["notes.txt".to_string()]),
        reprisefs::names::Verdict::Rename("report.txt".to_string())
    );
    std::fs::rename(&file, base.join(&wanted)).unwrap();
    let file = base.join(&wanted);
    assert!(file.is_file());

    reprisefs::props::set_read_only(&file, true).unwrap();
    assert!(
        reprisefs::props::inspect(&file, "report", &[])
            .unwrap()
            .read_only
    );
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o444
    );
    reprisefs::props::set_read_only(&file, false).unwrap();
    assert!(
        !reprisefs::props::inspect(&file, "report", &[])
            .unwrap()
            .read_only
    );

    // A folder with something in it is asked about; an empty one is written without a question.
    let full = base.join("Reports");
    std::fs::create_dir_all(full.join("2026")).unwrap();
    let empty = base.join("Empty");
    std::fs::create_dir_all(&empty).unwrap();
    assert!(folder_has_contents(&full));
    assert!(!folder_has_contents(&empty));
    reprisefs::props::set_read_only_tree(&full, true).unwrap();
    assert!(
        reprisefs::props::inspect(&full.join("2026"), "2026", &[])
            .unwrap()
            .read_only,
        "the tree write reaches the subfolder"
    );
    reprisefs::props::set_read_only_tree(&full, false).unwrap();
    std::fs::remove_dir_all(&base).unwrap();
}

/// Change... opens the chooser with "always" checked and greyed, so it only writes the file type's default.
#[test]
fn change_opens_the_chooser_with_always_checked_and_greyed() {
    use crate::dialogs::Dialog;
    use crate::place::Place;
    use reprisekit::controls::openwith;
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "notes").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    sheet_up(&mut ex, &path, &mut ctx);
    let sheet = ex.props.as_ref().map(|p| p.id());
    ex.choose_program_for(&path, sheet, &mut ctx);
    assert_eq!(ex.parent_of(ex.dialog_win()), PROPS);
    match ex.dialogs.up_mut() {
        Some(Dialog::ChooseProgram(c)) => {
            assert_eq!(
                c.ow.always,
                openwith::Check {
                    on: true,
                    enabled: false
                }
            );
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

/// The Confirm Attribute Changes box's hit test reads the look it was drawn
/// in: in Blue, a click 16 px right of a radio's left edge picks it.
#[test]
fn a_blue_attribute_box_picks_a_radio_by_its_label_16_px_in() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = crate::tests::test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    let mut ex =
        crate::tests::test_explorer(crate::Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let form = attr_form(
        &RO_TRUE,
        None,
        FOLDER,
        &ex.dialog_text,
        ex.dialog_px,
        TextUnits::ONE,
    );
    let only = form.item(ATTR_ONLY).expect("the this-folder radio").rect;
    ex.raise(crate::dialogs::Dialog::AttrConfirm(AttrConfirm {
        set: None,
        new_name: None,
        attrs: RO_TRUE,
        hidden: None,
        close: false,
        form,
    }));
    let mut c = Canvas::new(ATTR_SIZE.0 as u32, ATTR_SIZE.1 as u32);
    ex.draw_dialog(&mut c, &ctx);
    ex.dialog_event(
        repriseapp::Event::Pointer(repriseapp::PointerInput::Press {
            x: only.x + 16,
            y: only.y + 5,
            button: crate::BTN_LEFT,
            time: 0,
            mods: Default::default(),
        }),
        &mut ctx,
    );
    ex.dialog_event(
        repriseapp::Event::Pointer(repriseapp::PointerInput::Release {
            x: only.x + 16,
            y: only.y + 5,
            button: crate::BTN_LEFT,
            mods: Default::default(),
        }),
        &mut ctx,
    );
    let Some(crate::dialogs::Dialog::AttrConfirm(a)) = ex.dialog() else {
        panic!("the box stays up");
    };
    assert!(
        !attr_tree_picked(&a.form),
        "the click picks the this-folder radio"
    );
}

/// The attribute box gets the pointer's motion and leave: a radio lights
/// under the pointer, and nothing stays lit after press, release and leave. A
/// push button pressed and dragged off does not act on the release.
#[test]
fn the_attribute_box_is_left_unlit_after_press_release_and_leave() {
    use reprisekit::controls::form::Light;
    use reprisekit::pointer::Interaction;
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = crate::tests::test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    let mut ex =
        crate::tests::test_explorer(crate::Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let form = attr_form(
        &RO_TRUE,
        None,
        FOLDER,
        &ex.dialog_text,
        ex.dialog_px,
        TextUnits::ONE,
    );
    let only = form.index_of(ATTR_ONLY).expect("the this-folder radio");
    let cancel = form.index_of(ATTR_CANCEL).expect("Cancel");
    let (r, cr) = (form.items[only].rect, form.items[cancel].rect);
    ex.raise(crate::dialogs::Dialog::AttrConfirm(AttrConfirm {
        set: None,
        new_name: None,
        attrs: RO_TRUE,
        hidden: None,
        close: false,
        form,
    }));
    let mut c = Canvas::new(ATTR_SIZE.0 as u32, ATTR_SIZE.1 as u32);
    ex.draw_dialog(&mut c, &ctx);
    let form = |ex: &crate::Explorer| match ex.dialog() {
        Some(crate::dialogs::Dialog::AttrConfirm(a)) => a.form.clone(),
        _ => panic!("the box stays up"),
    };
    use repriseapp::{Event, PointerInput};
    let (x, y) = (r.x + 16, r.y + 5);
    let press = |x, y| {
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: crate::BTN_LEFT,
            time: 0,
            mods: Default::default(),
        })
    };
    let release = |x, y| {
        Event::Pointer(PointerInput::Release {
            x,
            y,
            button: crate::BTN_LEFT,
            mods: Default::default(),
        })
    };
    assert!(
        ex.dialog_event(Event::Pointer(PointerInput::Motion { x, y }), &mut ctx)
            .redraw
    );
    assert_eq!(form(&ex).lit(only, Light::Body), Interaction::Hot);
    ex.dialog_event(press(x, y), &mut ctx);
    ex.dialog_event(release(x, y), &mut ctx);
    assert!(
        ex.dialog_event(Event::Pointer(PointerInput::Leave), &mut ctx)
            .redraw
    );
    assert_eq!(
        form(&ex).lit(only, Light::Body),
        Interaction::Idle,
        "nothing stays lit"
    );
    ex.dialog_event(press(cr.x + 5, cr.y + 5), &mut ctx);
    assert_eq!(form(&ex).lit(cancel, Light::Body), Interaction::Pressed);
    ex.dialog_event(
        Event::Pointer(PointerInput::Motion { x: 2, y: 2 }),
        &mut ctx,
    );
    assert_eq!(form(&ex).lit(cancel, Light::Body), Interaction::Idle);
    ex.dialog_event(release(2, 2), &mut ctx);
    assert!(!form(&ex).holding());
}

#[test]
fn a_several_item_caption_cuts_a_long_first_name() {
    use crate::props_host::set_caption;
    assert_eq!(set_caption("a.txt"), "a.txt, ...");
    assert_eq!(
        set_caption("twenty-four chars, exact"),
        "twenty-four chars, exact, ..."
    );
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

/// Properties over several entries opens the combined sheet, named after the
/// focused one: its count arrives with the folder walk, and Read-only over a
/// non-empty folder asks how far it reaches first.
#[test]
fn properties_over_a_multi_selection_opens_the_combined_sheet() {
    use crate::place::Place;
    use reprisefs::props::format_contains;
    use reprisekit::classic::widgets::CheckState;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "aa").expect("write");
    std::fs::write(dir.path().join("b.txt"), "bbb").expect("write");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    std::fs::write(dir.path().join("sub/c.txt"), "c").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let at = |ex: &crate::Explorer, name: &str| {
        ex.items
            .iter()
            .position(|i| i.path.file_name().is_some_and(|n| n == name))
            .expect(name)
    };
    let (a, b, sub) = (at(&ex, "a.txt"), at(&ex, "b.txt"), at(&ex, "sub"));
    ex.sv.selection.set = [a, b, sub].into_iter().collect();
    ex.sv.selection.focus = Some(b);

    ex.properties(&mut ctx);
    let p = ex.props.as_ref().expect("the combined sheet");
    let first = ex.items[b].name.clone();
    assert_eq!(p.title(), format!("{first}, ... Properties"));
    assert_eq!(
        p.info.path,
        dir.path().join("b.txt"),
        "the focused one leads"
    );
    assert_eq!(row_value(&ex, "v_type"), "Multiple Types");
    assert_eq!(row_value(&ex, filesheet::COUNT), filesheet::calculating());
    ex.finish_puts(&mut ctx);
    assert_eq!(
        row_value(&ex, filesheet::COUNT),
        format_contains(3, 1, false)
    );

    let p = ex.props.as_mut().expect("the sheet");
    p.sheet
        .open_mut()
        .set_check_state(READ_ONLY, CheckState::On);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    let Some(crate::dialogs::Dialog::AttrConfirm(a)) = ex.take_up() else {
        panic!("a folder with something in it asks first");
    };
    assert_eq!(a.set.as_ref().map(Vec::len), Some(3));
    ex.attrs_confirmed(a, &mut ctx);
    ex.finish_puts(&mut ctx);
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode();
    assert_eq!(
        mode(&dir.path().join("sub/c.txt")) & 0o222,
        0,
        "down the tree"
    );
    let p = ex.props.as_ref().expect("Apply keeps the sheet");
    assert_eq!(p.set.as_ref().and_then(|s| s.read_only), Some(true));
    assert!(!p.dirty(), "the sheet shows what was written");
    for f in ["a.txt", "b.txt", "sub/c.txt", "sub"] {
        let path = dir.path().join(f);
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).expect("chmod back");
    }
}

/// Hidden over a set of files hides each by its leading dot; OK closes the sheet once they are renamed.
#[test]
fn hidden_over_a_set_renames_each_item() {
    use crate::place::Place;
    use reprisekit::classic::widgets::CheckState;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "a").expect("write");
    std::fs::write(dir.path().join("b.txt"), "b").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let n = ex.items.len();
    ex.sv.selection.select_all(n);
    ex.properties(&mut ctx);
    let p = ex.props.as_mut().expect("the combined sheet");
    p.sheet.open_mut().set_check_state(HIDDEN, CheckState::On);
    assert!(p.dirty());
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none(), "OK closes the sheet");
    for f in [".a.txt", ".b.txt"] {
        assert!(dir.path().join(f).exists(), "{f}");
    }
}

/// A folder's sheet has Sharing after General; a file and a shortcut together
/// get Compatibility and a Summary with nothing in common. General's writes
/// still go through with another page open.
#[test]
fn folder_and_shortcut_set_sheets_get_their_tabs() {
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    std::fs::write(dir.path().join("a.txt"), "a").expect("write");
    let app = "[Desktop Entry]\nType=Application\nName=App\nExec=app\n";
    reprisefs::apps::write_launcher(&dir.path().join("app.desktop"), app).expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&dir.path().join("sub"), "sub", "sub", &mut ctx);
    let labels = |ex: &crate::Explorer| {
        ex.props
            .as_ref()
            .expect("a sheet")
            .sheet
            .tabs
            .labels
            .clone()
    };
    assert_eq!(labels(&ex), ["General", "Sharing", "Customize"]);

    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_tab(1);
    p.general_mut().set_check(HIDDEN, true);
    assert!(p.dirty(), "Hidden on General moved with Sharing open");

    ex.props = None;
    let n = ex.items.len();
    ex.sv.selection.set = (0..n)
        .filter(|&i| ex.items[i].path.extension().is_some())
        .collect();
    ex.properties(&mut ctx);
    assert_eq!(labels(&ex), ["General", "Compatibility", "Summary"]);
}

/// Advanced Attributes opens on the flags the file carries; its OK hands the
/// archive box to the sheet, which lights Apply, and Apply writes the flag.
/// Without user attributes on the file system both boxes are greyed.
#[test]
fn advanced_attributes_hands_the_archive_box_to_apply() {
    use crate::place::Place;
    use reprisekit::controls::filesheet::{ADV_ARCHIVE, ADVANCED, robots_chosen};
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "a").expect("write");
    if !reprisefs::meta::supported(&f) {
        return;
    }
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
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
    let Some(crate::dialogs::Dialog::Advanced { form, .. }) = ex.take_up() else {
        unreachable!()
    };
    ex.advanced_chosen(&form);
    assert!(ex.props.as_ref().is_some_and(|p| p.dirty()), "Apply lights");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(
        reprisefs::meta::robots(&f, reprisefs::meta::BACKUP),
        Some(false)
    );
    assert!(!ex.props.as_ref().is_some_and(|p| p.dirty()), "written");
}

/// A file's Summary tab opens on what the file says about itself; a typed
/// field lights Apply, and Apply writes it where desktop search tools read it.
#[test]
fn a_files_summary_writes_its_fields() {
    use crate::place::Place;
    use reprisekit::controls::filesheet::SUMMARY_IDS;
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "a").expect("write");
    if !reprisefs::meta::supported(&f) {
        return;
    }
    reprisefs::meta::set_summary(&f, reprisefs::meta::AUTHOR, "Ann").expect("xattr");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    assert_eq!(p.sheet.tabs.labels, ["General", "Summary", "Checksums"]);
    p.sheet.open_tab(1);
    let page = p.sheet.open_mut();
    assert!(matches!(
        page.item(SUMMARY_IDS[2]).map(|i| &i.control),
        Some(Control::Edit { edit, .. }) if edit.text() == "Ann"
    ));
    page.focus_id(SUMMARY_IDS[0]);
    page.key(reprisekit::controls::form::Key::Char('Q'));
    assert!(p.dirty());
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(
        reprisefs::meta::get(&f, reprisefs::meta::TITLE).expect("read"),
        Some("Q".to_string())
    );
    assert!(!ex.props.as_ref().is_some_and(|p| p.dirty()), "written");
}

/// A Summary field the file can't take (no write permission for its attributes) puts an error
/// box up over the sheet, which stays open with the edit.
#[test]
fn a_summary_the_file_refuses_keeps_the_sheet_and_says_so() {
    use crate::place::Place;
    use reprisekit::controls::filesheet::SUMMARY_IDS;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "a").expect("write");
    if !reprisefs::meta::supported(&f) {
        return;
    }
    std::fs::set_permissions(&f, PermissionsExt::from_mode(0o444)).expect("chmod");
    if reprisefs::meta::set_summary(&f, reprisefs::meta::AUTHOR, "x").is_ok() {
        return;
    }
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_tab(1);
    let page = p.sheet.open_mut();
    page.focus_id(SUMMARY_IDS[0]);
    page.key(reprisekit::controls::form::Key::Char('Q'));
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        matches!(ex.dialog(), Some(crate::dialogs::Dialog::Message { text, .. }) if text.starts_with("Cannot change a.txt")),
        "the error box is up"
    );
    assert!(ex.props.is_some(), "the sheet stays open");
}

/// Ctrl+V asks for the clipboard and lands in the focused Comments memo;
/// Ctrl+C and Ctrl+X hand its selection back, Ctrl+X removing it.
#[test]
fn the_sheets_fields_take_the_clipboard() {
    use crate::place::Place;
    use reprisekit::controls::filesheet::SUMMARY_IDS;
    use reprisekit::textedit::{EditKey, keysym};
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_tab(1);
    p.sheet.open_mut().focus_id(SUMMARY_IDS[5]);
    let ctrl = |sym: u32| {
        repriseapp::Event::Key(repriseapp::KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl: true,
                ..Default::default()
            },
            edit: reprisekit::textedit::key_for(sym, true, false, None),
        })
    };
    let comments = |ex: &crate::Explorer| {
        ex.props
            .as_ref()
            .and_then(|p| p.sheet.open().focused_edit())
            .and_then(|e| e.copy_text())
    };
    assert!(ex.props_event(ctrl(u32::from(b'v')), &mut ctx).paste);
    ex.props_event(repriseapp::Event::Pasted("one\ntwo".into()), &mut ctx);
    assert!(ex.props.as_ref().is_some_and(|p| p.dirty()), "Apply lights");
    assert_eq!(comments(&ex).as_deref(), Some(""), "nothing selected");
    ex.props
        .as_mut()
        .expect("the sheet")
        .sheet
        .open_mut()
        .key(reprisekit::controls::form::Key::Edit(EditKey::SelectAll));
    let copy = ex.props_event(ctrl(u32::from(b'c')), &mut ctx).copy;
    assert_eq!(copy.as_deref(), Some("one\ntwo"));
    let cut = ex.props_event(ctrl(u32::from(b'x')), &mut ctx).copy;
    assert_eq!(cut.as_deref(), Some("one\ntwo"));
    assert_eq!(comments(&ex).as_deref(), Some(""));
    let left = ex.props_event(ctrl(keysym::HOME), &mut ctx).copy;
    assert_eq!(left, None, "no clipboard for another key");
}

#[test]
fn a_late_paste_lands_in_the_name_field_its_ctrl_v_was_pressed_in_after_a_tab() {
    fn sheet(ex: &crate::Explorer) -> &reprisekit::controls::propsheet::PropSheet {
        &ex.props.as_ref().expect("the sheet").sheet
    }
    use crate::place::Place;
    use reprisekit::controls::filesheet::NAME;
    use reprisekit::textedit::keysym;
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    assert!(p.sheet.focus_control(NAME));
    let key = |sym: u32, ctrl: bool| {
        repriseapp::Event::Key(repriseapp::KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl,
                ..Default::default()
            },
            edit: reprisekit::textedit::key_for(sym, ctrl, false, None),
        })
    };
    assert!(ex.props_event(key(u32::from(b'v'), true), &mut ctx).paste);
    ex.props_event(key(keysym::TAB, false), &mut ctx);
    let tabbed = sheet(&ex).open().focus();
    assert_ne!(
        tabbed,
        sheet(&ex).open().index_of(NAME),
        "Tab left the name field"
    );
    ex.props_event(repriseapp::Event::Pasted("XPASTE".into()), &mut ctx);
    assert_eq!(sheet(&ex).pages[0].edit_text(NAME), "XPASTE");
    assert_eq!(
        sheet(&ex).open().focus(),
        tabbed,
        "the paste moves no focus"
    );
}

/// Change Icon... opens on the folder's icon; its OK hands the pick to the
/// sheet, which lights Apply, and Apply writes the folder's .directory.
/// Restore Defaults and OK then take the icon off again.
#[test]
fn change_icon_gives_a_folder_its_own_icon() {
    use crate::place::Place;
    use reprisekit::controls::filesheet::{CHANGE_ICON, CHANGE_ICON_OK, CHANGE_ICON_RESTORE};
    use reprisekit::controls::form;
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&sub, "sub", "sub", &mut ctx);
    ex.finish_puts(&mut ctx);
    let page = |ev| reprisekit::controls::propsheet::Event::Page(2, ev);
    ex.props_outcome(page(form::Event::Pressed(CHANGE_ICON)), &mut ctx);
    let Some(crate::dialogs::Dialog::ChangeIcon { form, name, .. }) = ex.dialogs.up_mut() else {
        panic!("Change Icon is up");
    };
    assert_eq!(name, "sub");
    assert!(matches!(
        form.item("ci_list").map(|i| &i.control),
        Some(Control::IconList(l)) if l.picked() == Some("folder")
    ));
    ex.take_up();
    ex.icon_chosen(Some("folder-music".to_string()), &mut ctx);
    assert!(ex.props.as_ref().is_some_and(|p| p.dirty()), "Apply lights");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(
        reprisefs::meta::folder_icon(&sub).as_deref(),
        Some("folder-music")
    );

    ex.props_outcome(page(form::Event::Pressed(CHANGE_ICON)), &mut ctx);
    ex.dialog_outcome(form::Event::Pressed(CHANGE_ICON_RESTORE), &mut ctx);
    ex.dialog_outcome(form::Event::Pressed(CHANGE_ICON_OK), &mut ctx);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(
        reprisefs::meta::folder_icon(&sub),
        None,
        "the standard folder"
    );
}

#[test]
fn the_wheel_scrolls_the_change_icon_list() {
    use crate::Explorer;
    use crate::place::Place;
    use repriseapp::{Event, PointerInput};
    use reprisekit::controls::filesheet::CHANGE_ICON;
    use reprisekit::controls::form;
    use reprisekit::controls::iconlist::IconList;
    use reprisekit::pointer::WHEEL_ROWS;
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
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
        Event::Pointer(PointerInput::Scroll {
            x: r.x + 20,
            y: r.y + 20,
            rows: WHEEL_ROWS,
        }),
        &mut ctx,
    );
    assert_eq!(list(&mut ex).1.left, 1, "one notch, one column");
}

/// A sheet read again after Apply's write stays on the tab it was on; a sheet opened afresh
/// opens where it always does, on Shortcut for a launcher.
#[test]
fn apply_keeps_the_sheet_on_its_tab() {
    use crate::place::Place;
    use reprisekit::controls::propsheet;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (shell, a) = (dir.path().join("shell.desktop"), dir.path().join("a.txt"));
    reprisefs::apps::write_launcher(
        &shell,
        "[Desktop Entry]\nType=Application\nName=Shell\nExec=/bin/sh\n",
    )
    .expect("write");
    std::fs::write(&a, "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let open_tab = |ex: &crate::Explorer| {
        let tabs = &ex.props.as_ref().expect("the sheet").sheet.tabs;
        tabs.labels[tabs.open].clone()
    };
    for (path, tab) in [(&shell, 0), (&a, 1)] {
        sheet_up(&mut ex, path, &mut ctx);
        let p = ex.props.as_mut().expect("the sheet");
        p.sheet.tabs.open = 0;
        p.sheet.open_mut().set_check(READ_ONLY, true);
        p.sheet.tabs.open = tab;
        let was = p.sheet.tabs.labels[tab].clone();
        let opened = p.opened;
        ex.props_outcome(propsheet::Event::Apply, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            ex.acting.is_empty() && ex.props_due.is_none()
        });
        assert_eq!(ex.props.as_ref().map(|p| p.opened), Some(opened));
        assert_eq!(open_tab(&ex), was, "{} stays on {was}", path.display());
    }
    sheet_up(&mut ex, &shell, &mut ctx);
    assert_eq!(open_tab(&ex), "Shortcut");
}

/// A launcher's sheet opens on Shortcut. A typed Start in lights Apply, and
/// Apply writes Path= keeping the file's other lines; Find Target opens the
/// program's folder; Change Icon's pick is written as Icon=.
#[test]
fn a_launchers_shortcut_tab_writes_its_keys() {
    use crate::place::Place;
    use reprisekit::controls::filesheet::{
        CHANGE_ICON, CHANGE_ICON_RESTORE, FIND_TARGET, SHORTCUT_IDS,
    };
    use reprisekit::controls::form;
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("shell.desktop");
    reprisefs::apps::write_launcher(
        &path,
        "[Desktop Entry]\nType=Application\nName=Shell\nComment[de]=Eine Shell\nExec=/bin/sh\n",
    )
    .expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&path, "Shell", "Shell", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    assert_eq!(
        p.sheet.tabs.labels,
        ["General", "Shortcut", "Compatibility"]
    );
    assert_eq!(p.sheet.tabs.open, 1);
    let page = p.sheet.open_mut();
    page.focus_id(SHORTCUT_IDS[1]);
    for c in "/tmp".chars() {
        page.key(form::Key::Char(c));
    }
    assert!(p.dirty(), "Apply lights");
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
        [vec![
            std::ffi::OsString::from("reprise-explorer"),
            "--select".into(),
            "/bin/sh".into()
        ]]
    );
    assert!(ex.props.is_some(), "the sheet stays up");

    ex.props_outcome(on_page(form::Event::Pressed(CHANGE_ICON)), &mut ctx);
    let Some(crate::dialogs::Dialog::ChangeIcon { form, .. }) = ex.dialog() else {
        panic!("Change Icon is up");
    };
    assert!(form.item(CHANGE_ICON_RESTORE).is_none(), "a launcher's box");
    ex.take_up();
    ex.icon_chosen(Some("utilities-terminal".to_string()), &mut ctx);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none(), "OK closed the sheet");
    let text = std::fs::read_to_string(&path).expect("read");
    assert!(
        text.ends_with("Path=/tmp\nIcon=utilities-terminal\n"),
        "{text}"
    );
}

/// The Start menu's entries carry neither the execute bit nor Allow Launching's marker.
#[test]
fn a_start_menu_entry_of_ones_own_has_change_icon() {
    use reprisekit::controls::{filesheet::CHANGE_ICON, form, propsheet};
    use std::os::unix::fs::PermissionsExt;
    let _guard = crate::tests::TRASH_ENV
        .lock()
        .unwrap_or_else(|e| e.into_inner());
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
    assert!(matches!(
        ex.dialog(),
        Some(crate::dialogs::Dialog::ChangeIcon { .. })
    ));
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
    use crate::dialogs::Dialog;
    use crate::place::Place;
    use crate::props_picture::PICTURE_BROWSE;
    use reprisekit::controls::filesheet::{CHANGE_ICON, CHANGE_ICON_BROWSE, CHANGE_ICON_OK};
    use reprisekit::controls::form;
    use reprisekit::raster::{Canvas, to_png_with_alpha};
    let _env = (crate::tests::TRASH_ENV.lock()).unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().expect("a temp dir");
    let at = |name: &str| dir.path().join(name);
    let path = at("tool.desktop");
    let text = "[Desktop Entry]\nType=Application\nName=Tool\nExec=/bin/sh\nIcon=tool\n";
    reprisefs::apps::write_launcher(&path, text).expect("write");
    let mut wide = Canvas::new(600, 300);
    wide.fill_rect(
        wide.bounds(),
        reprisekit::theme::Color::rgb(0x20, 0x40, 0x60),
    );
    std::fs::write(at("wide.png"), to_png_with_alpha(&wide)).expect("write");
    std::fs::write(at("notes.txt"), "no picture").expect("write");

    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&path, "Tool", "Tool", &mut ctx);
    let on_page = |ev| reprisekit::controls::propsheet::Event::Page(1, ev);
    ex.props_outcome(on_page(form::Event::Pressed(CHANGE_ICON)), &mut ctx);
    ex.dialog_outcome(form::Event::Pressed(CHANGE_ICON_BROWSE), &mut ctx);
    assert!(ex.picture_browse().is_some(), "the file dialog is up");
    assert_eq!(
        ex.parent_of(PICTURE_BROWSE),
        ex.dialog_win(),
        "over the box"
    );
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
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    let written = std::fs::read_to_string(&path).expect("read");
    assert!(
        written.ends_with(&format!("Icon={}\n", icon.display())),
        "{written}"
    );
    let png = std::fs::read(&icon).expect("the picture is in its place");
    let own = reprisekit::icontheme::png_to_canvas(&png, 1024).expect("a PNG");
    assert_eq!((own.width, own.height), (256, 256), "small and square");
    assert_eq!((own.pixels[0], own.pixels[128 * 256]), (0, 0xFF20_4060));

    ex.open_properties(&path, "Tool", "Tool", &mut ctx);
    ex.icon_chosen(Some("utilities-terminal".to_string()), &mut ctx);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(icon.exists(), "a copy of the shortcut may wear it");
}

/// A symlink's sheet: General (Type "Shortcut", Description its target's
/// name) and Shortcut, open on Shortcut with the target. Find Target selects
/// the target; Apply with a new Target points the link there.
#[test]
fn a_symlinks_shortcut_tab_points_it_elsewhere() {
    use crate::place::Place;
    use reprisekit::controls::filesheet::{FIND_TARGET, SHORTCUT_IDS};
    use reprisekit::controls::form;
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    std::fs::create_dir(real.join("Documents")).expect("mkdir");
    std::fs::create_dir(real.join("Music")).expect("mkdir");
    let link = real.join("Docs");
    std::os::unix::fs::symlink("Documents", &link).expect("symlink");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(real.clone()), &mut ctx);
    ex.open_properties(&link, "Docs", "Docs", &mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    assert_eq!(p.sheet.tabs.labels, ["General", "Shortcut"]);
    assert_eq!(p.sheet.tabs.open, 1);
    let label = |page: &form::Form, id: &str| match page.item(id).map(|i| &i.control) {
        Some(form::Control::Label { text, .. }) => text.clone(),
        _ => panic!("{id}"),
    };
    assert_eq!(label(&p.sheet.pages[0], "v_type"), "Shortcut");
    assert_eq!(label(&p.sheet.pages[0], "v_desc"), "Documents");
    assert_eq!(label(p.sheet.open(), "sc_type"), "File Folder");
    let folder = crate::place::shown(&real);
    assert_eq!(label(p.sheet.open(), "sc_where"), folder, "the whole path");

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
    for c in "Music".chars() {
        page.key(form::Key::Char(c));
    }
    assert!(p.dirty(), "Apply lights");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none(), "OK closed the sheet");
    assert_eq!(
        std::fs::read_link(&link).expect("still a link"),
        std::path::PathBuf::from("Music")
    );
}

/// A web link's sheet: General (Type "Internet Shortcut") and Web Document,
/// open on it with the URL; OK with a new URL writes URL= back.
#[test]
fn a_web_links_web_document_tab_writes_its_url() {
    use crate::place::Place;
    use reprisekit::controls::filesheet::SHORTCUT_IDS;
    use reprisekit::controls::form;
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("ex.desktop");
    let text = reprisefs::apps::link_text("Example", "https://example.org/").expect("text");
    reprisefs::apps::write_launcher(&path, &text).expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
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
    page.key(form::Key::Edit(reprisekit::textedit::EditKey::End {
        select: false,
    }));
    for c in "news".chars() {
        page.key(form::Key::Char(c));
    }
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none(), "OK closed the sheet");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        text.replace("URL=https://example.org/", "URL=https://example.org/news")
    );
}

#[test]
fn change_reads_a_links_target_off_the_loop() {
    use crate::dialogs::Dialog;
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    std::fs::write(real.join("notes.txt"), "notes").expect("write");
    let link = real.join("link.txt");
    std::os::unix::fs::symlink("notes.txt", &link).expect("symlink");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(real.clone()), &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    sheet_up(&mut ex, &link, &mut ctx);
    let sheet = ex.props.as_ref().map(|p| p.id());
    ex.held = Some(gate.clone());
    ex.choose_program_for(&link, sheet, &mut ctx);
    assert!(ex.dialog().is_none(), "no chooser before the read lands");

    drop(closed);
    ex.held = None;
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    match ex.dialog() {
        Some(Dialog::ChooseProgram(c)) => assert_eq!(c.path, real.join("notes.txt")),
        _ => panic!("the chooser is up"),
    }
}

#[test]
fn find_target_answering_late_selects_it_on_a_later_wake() {
    use crate::place::Place;
    use reprisekit::controls::filesheet::FIND_TARGET;
    use reprisekit::controls::form;
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    std::fs::create_dir(real.join("Documents")).expect("mkdir");
    let link = real.join("Docs");
    std::os::unix::fs::symlink("Documents", &link).expect("symlink");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(real.clone()), &mut ctx);
    ex.open_properties(&link, "Docs", "Docs", &mut ctx);
    assert!(ex.props.is_some(), "the sheet");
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

/// Closing the sheet under Confirm Attribute Changes gives the question its Cancel: nothing is
/// written and no box is left to answer for a sheet that is gone.
#[test]
fn closing_the_sheet_under_its_attribute_question_writes_nothing_and_leaves_no_box() {
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.path().join("Reports");
    std::fs::create_dir_all(&full).expect("mkdir");
    std::fs::write(full.join("a.txt"), "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&full, "Reports", "Reports", &mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_mut().expect("the sheet");
    p.sheet.open_mut().set_check(HIDDEN, true);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    assert!(matches!(
        ex.dialog(),
        Some(crate::dialogs::Dialog::AttrConfirm(_))
    ));

    ex.event(PROPS, repriseapp::Event::CloseRequest, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none(), "the sheet closes");
    assert!(ex.dialogs.is_empty(), "no box is left");
    assert!(full.exists(), "the folder is not hidden");
}

/// Closing the sheet takes its Change... chooser down with it, while a box of the folder
/// window's waiting behind the chooser stays.
#[test]
fn closing_the_sheet_takes_its_change_chooser_and_leaves_the_other_boxes() {
    use crate::dialogs::Dialog;
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "notes").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&path, "notes.txt", "notes.txt", &mut ctx);
    let sheet = ex.props.as_ref().map(|p| p.id());
    ex.choose_program_for(&path, sheet, &mut ctx);
    ex.message_box("Explorer", "x", &mut ctx);
    assert!(matches!(ex.dialog(), Some(Dialog::ChooseProgram(_))));

    ex.event(PROPS, repriseapp::Event::CloseRequest, &mut ctx);
    assert!(ex.props.is_none(), "the sheet closes");
    assert_eq!(ex.dialogs.len(), 1, "the chooser is gone");
    assert!(matches!(ex.dialog(), Some(Dialog::Message { .. })));
}

/// The sheet's Cancel takes its boxes too, one waiting behind a box of the folder window's
/// included.
#[test]
fn the_sheets_cancel_takes_a_sheet_box_waiting_behind_another() {
    use crate::dialogs::Dialog;
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    ex.message_box("Explorer", "x", &mut ctx);
    ex.advanced_attributes(FOLDER, None, &mut ctx);
    assert_eq!(ex.dialogs.len(), 2);

    ex.props_outcome(reprisekit::controls::propsheet::Event::Cancel, &mut ctx);
    assert!(ex.props.is_none(), "the sheet closes");
    assert_eq!(ex.dialogs.len(), 1, "Advanced Attributes is gone");
    assert!(matches!(ex.dialog(), Some(Dialog::Message { .. })));
}

/// OK's write landing closes the sheet and takes the sheet's attribute question with it: a set's
/// question, which carries its own paths, writes nothing once its sheet is gone.
#[test]
fn a_set_question_whose_sheet_a_landing_write_closed_writes_nothing() {
    use crate::dialogs::Dialog;
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let paths: Vec<PathBuf> = ["a.txt", "b.txt"]
        .iter()
        .map(|n| dir.path().join(n))
        .collect();
    for p in &paths {
        std::fs::write(p, "x").expect("write");
    }
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let n = ex.items.len();
    ex.sv.selection.select_all(n);
    ex.properties(&mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_mut().expect("the combined sheet");
    p.sheet
        .open_mut()
        .set_check_state(READ_ONLY, CheckState::On);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    assert!(ex.props.is_some(), "the sheet stays until the write lands");
    let form = attr_form(
        &AttrMoves::default(),
        Some(true),
        filesheet::Subject::Set { has_dir: false },
        &ex.dialog_text,
        ex.dialog_px,
        TextUnits::ONE,
    );
    ex.raise(Dialog::AttrConfirm(AttrConfirm {
        set: Some(paths.clone()),
        new_name: None,
        attrs: AttrMoves::default(),
        hidden: Some(true),
        close: false,
        form,
    }));
    drop(writing);
    ex.held = None;
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none(), "OK's write closed the sheet");

    ex.dialog_outcome(
        reprisekit::controls::form::Event::Pressed(ATTR_OK),
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert!(ex.dialogs.is_empty(), "no box is left");
    assert!(paths.iter().all(|p| p.exists()), "nothing is hidden");
}

/// A box the sheet raised covers the sheet and a plain box the folder window; the error box
/// and the program picker cover the box they stack on.
#[test]
fn a_sheets_box_covers_the_sheet_and_a_plain_box_the_folder_window() {
    use crate::place::Place;
    use repriseapp::MAIN;
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    ex.advanced_attributes(FOLDER, None, &mut ctx);
    assert_eq!(ex.parent_of(crate::DIALOG), PROPS);
    assert_eq!(ex.parent_of(crate::browse::ERROR), crate::DIALOG);
    assert_eq!(ex.parent_of(crate::PROGRAM_BROWSE), crate::DIALOG);
    assert_eq!(ex.parent_of(PROPS), MAIN);

    ex.dismiss_up(&mut ctx);
    ex.message_box("Explorer", "x", &mut ctx);
    assert_eq!(ex.parent_of(crate::DIALOG), MAIN);
}

/// A sheet opened over one whose box is up replaces it, and the box leaves with the sheet it
/// was raised for instead of answering for the new one.
#[test]
fn a_sheet_replaced_by_another_takes_its_box_with_it() {
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&a, "a.txt", "a.txt", &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.advanced_attributes(FOLDER, None, &mut ctx);
    assert!(matches!(
        ex.dialog(),
        Some(crate::dialogs::Dialog::Advanced { .. })
    ));

    ex.open_properties(&b, "b.txt", "b.txt", &mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_ref().expect("the sheet");
    assert_eq!(p.title(), "b.txt Properties");
    assert!(
        ex.dialogs.is_empty(),
        "Advanced Attributes left with a.txt's sheet"
    );
}

/// Types `name` into the sheet's Name field.
fn type_sheet_name(ex: &mut crate::Explorer, name: &str) {
    if let Some(Item {
        control: Control::Edit { edit, .. },
        ..
    }) = ex
        .props
        .as_mut()
        .expect("the sheet")
        .sheet
        .open_mut()
        .item_mut(NAME)
    {
        *edit = TextEdit::new(name, false);
    }
}

/// The sheet's rename refusal covers the sheet, while a box the folder window raises behind it
/// covers the folder window; a sheet opened from the folder window in its place takes the
/// refusal and leaves the folder window's box.
#[test]
fn a_refusal_the_sheet_raises_covers_the_sheet_and_leaves_with_it() {
    use crate::dialogs::Dialog;
    use crate::place::Place;
    use repriseapp::MAIN;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&a, "a", "a", &mut ctx);
    ex.finish_puts(&mut ctx);
    type_sheet_name(&mut ex, "b");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if *text == reprisefs::names::taken_text("a.txt"))
    );
    assert_eq!(ex.parent_of(ex.dialog_win()), PROPS);
    ex.message_box("Explorer", "about the folder", &mut ctx);

    ex.open_properties(&b, "b", "b", &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(
        ex.props.as_ref().map(|p| p.title()).as_deref(),
        Some("b Properties")
    );
    assert_eq!(ex.dialogs.len(), 1, "the refusal left with a.txt's sheet");
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if text == "about the folder")
    );
    assert_eq!(ex.parent_of(ex.dialog_win()), MAIN);
}

/// An attribute write that fails says so over the sheet, and the box stays up over the sheet
/// read again after the write.
#[test]
fn a_failed_attribute_write_covers_the_sheet_read_again_after_it() {
    use crate::dialogs::Dialog;
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    ex.finish_puts(&mut ctx);
    let gone = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let sheet = ex.props.as_ref().expect("the sheet").id();
    ex.attrs_written(Err(gone), &f, &f, false, sheet, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_some(), "the sheet stays up");
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if text.starts_with("Cannot change a.txt")),
        "the error box is up"
    );
    assert_eq!(ex.parent_of(ex.dialog_win()), PROPS);
}

/// The sheet's Apply that outlives its deadline gives up in a box over the sheet.
#[test]
fn a_sheets_apply_past_its_deadline_gives_up_over_the_sheet() {
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&f, "a", "a", &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.action_deadline = std::time::Duration::from_millis(20);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    type_sheet_name(&mut ex, "c");
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert_eq!(ex.parent_of(ex.dialog_win()), PROPS);
    drop(writing);
    ex.held = None;
}

/// Opens `path`'s sheet and waits till it is up.
fn sheet_up(ex: &mut crate::Explorer, path: &Path, ctx: &mut repriseapp::Ctx) {
    let name = path.file_name().expect("a name").to_string_lossy();
    ex.open_properties(path, &name, &name, ctx);
    crate::tests::wake_until(ex, ctx, |ex| {
        ex.props.as_ref().is_some_and(|p| p.info.path == path)
    });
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

/// A write that fails after another file's sheet replaced the sheet that asked for it says
/// so over the folder window, and stays up when the new sheet closes.
#[test]
fn a_failure_landing_after_its_sheet_was_replaced_covers_the_folder_window() {
    use crate::dialogs::Dialog;
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (full, b) = (dir.path().join("Reports"), dir.path().join("b.txt"));
    std::fs::create_dir_all(full.join("sub")).expect("mkdir");
    std::fs::write(&b, "b").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    confirm_read_only_held(&mut ex, &full, &gate, &mut ctx);
    sheet_up(&mut ex, &b, &mut ctx);
    std::fs::remove_dir_all(&full).expect("rm");
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if text.starts_with("Cannot change Reports")),
        "the write's failure is up"
    );
    assert_eq!(ex.parent_of(ex.dialog_win()), repriseapp::MAIN);
    assert_eq!(ex.props.as_ref().map(|p| p.info.path.clone()), Some(b));
    ex.props_event(repriseapp::Event::CloseRequest, &mut ctx);
    assert!(ex.dialog().is_some(), "the failure stays up");
}

/// An error a sheet raised while another file's sheet was being read stays up to be read once
/// that sheet replaces it, over the folder window, while the sheet's other boxes leave with it.
#[test]
fn an_error_raised_just_before_another_files_sheet_goes_up_stays_over_the_folder_window() {
    use crate::dialogs::Dialog;
    use crate::place::Place;
    use reprisekit::controls::{form, propsheet};
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    sheet_up(&mut ex, &a, &mut ctx);
    let id = ex.props.as_ref().expect("a's sheet").id();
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
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if text == "Cannot change a.txt"),
        "a's error is up"
    );
    assert_eq!(ex.dialogs.len(), 1, "Advanced left with a's sheet");
    assert_eq!(ex.parent_of(ex.dialog_win()), repriseapp::MAIN);
    ex.props_event(repriseapp::Event::CloseRequest, &mut ctx);
    assert!(ex.dialog().is_some(), "b's sheet closing leaves a's error");
}

/// The read of a sheet after its Apply, landing after another file's sheet replaced it, leaves
/// the new sheet showing its own file.
#[test]
fn a_read_after_apply_landing_after_its_sheet_was_replaced_leaves_the_new_sheet() {
    use crate::place::Place;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (full, b) = (dir.path().join("Reports"), dir.path().join("b.txt"));
    std::fs::create_dir_all(full.join("sub")).expect("mkdir");
    std::fs::write(&b, "b").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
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
    assert_eq!(
        ex.props.as_ref().map(|p| p.title()).as_deref(),
        Some("b.txt Properties")
    );
    assert!(ex.dialog().is_none());
    for p in [full.join("sub"), full.clone()] {
        std::fs::set_permissions(&p, PermissionsExt::from_mode(0o755)).expect("chmod back");
    }
}

/// The read of a set's sheet after its Apply, landing after another file's sheet replaced it,
/// leaves the new sheet showing its own file.
#[test]
fn a_sets_read_after_apply_landing_after_its_sheet_was_replaced_leaves_the_new_sheet() {
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let [a, b, c] = ["a.txt", "b.txt", "c.txt"].map(|n| dir.path().join(n));
    for f in [&a, &b, &c] {
        std::fs::write(f, "x").expect("write");
    }
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_paths_properties(&[a, b], &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.props.as_ref().is_some_and(|p| p.set.is_some())
    });
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    apply_read_only_held(&mut ex, &gate, &mut ctx);
    sheet_up(&mut ex, &c, &mut ctx);
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.acting.is_empty() && ex.props_due.is_none()
    });
    let p = ex.props.as_ref().expect("a sheet");
    assert!(p.set.is_none(), "the set's read leaves c.txt's sheet");
    assert_eq!(p.info.path, c);
    assert_eq!(p.title(), "c.txt Properties");
}

/// Apply's look into a folder, landing after another file's sheet replaced the folder's,
/// asks nothing over the new sheet and writes nothing.
#[test]
fn a_question_due_after_its_sheet_was_replaced_is_not_asked() {
    use crate::place::Place;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (full, b) = (dir.path().join("Reports"), dir.path().join("b.txt"));
    std::fs::create_dir_all(full.join("sub")).expect("mkdir");
    std::fs::write(&b, "b").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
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

/// Apply on a file whose sheet another file's replaced before the write began writes the file
/// it was pressed for.
#[test]
fn an_apply_landing_after_its_sheet_was_replaced_writes_the_file_it_was_for() {
    use crate::place::Place;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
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

/// A rename landing after its sheet closed and the same file's sheet opened again moves the
/// new sheet to the renamed file, so its next Apply finds the file.
#[test]
fn a_rename_landing_after_the_same_files_sheet_was_opened_again_moves_the_new_sheet() {
    use reprisekit::controls::propsheet::Event as Sheet;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(
        crate::place::Place::Folder(dir.path().to_path_buf()),
        &mut ctx,
    );
    sheet_up(&mut ex, &a, &mut ctx);
    type_sheet_name(&mut ex, "b.txt");
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    press_held(&mut ex, Sheet::Apply, &gate, &mut ctx);
    ex.props_event(repriseapp::Event::CloseRequest, &mut ctx);
    sheet_up(&mut ex, &a, &mut ctx);
    let reopened = ex.props.as_ref().expect("the sheet").id();
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.acting.is_empty() && ex.props_due.is_none()
    });
    assert!(b.exists(), "the rename landed");
    let p = ex.props.as_ref().expect("the reopened sheet stays up");
    assert_eq!(p.id(), reopened);
    assert_eq!(p.info.path, b);
    assert_eq!(p.title(), "b.txt Properties");
}

/// OK whose write lands after another file's sheet replaced its sheet writes its own file and
/// leaves the new sheet up.
#[test]
fn an_ok_landing_after_its_sheet_was_replaced_leaves_the_new_sheet_up() {
    use reprisekit::controls::propsheet::Event as Sheet;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(
        crate::place::Place::Folder(dir.path().to_path_buf()),
        &mut ctx,
    );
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

/// Apply on a folder whose sheet closed before its question was due asks nothing, and leaves
/// the folder's name and attributes as they were.
#[test]
fn a_question_due_after_its_sheet_closed_is_not_asked_and_nothing_it_held_is_written() {
    use reprisekit::controls::propsheet::Event as Sheet;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.path().join("Reports");
    std::fs::create_dir_all(full.join("sub")).expect("mkdir");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(
        crate::place::Place::Folder(dir.path().to_path_buf()),
        &mut ctx,
    );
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
    assert!(ex.dialog().is_none(), "nothing is asked");
    assert!(full.exists(), "Reports keeps its name");
    assert!(!dir.path().join("Done").exists());
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode();
    assert_ne!(mode(&full) & 0o200, 0, "Reports is left writable");
}

/// A rename landing after another file's sheet replaced its sheet renames the file it was
/// pressed for and leaves the new sheet showing its own file.
#[test]
fn a_rename_landing_after_its_sheet_was_replaced_renames_its_own_file() {
    use reprisekit::controls::propsheet::Event as Sheet;
    let dir = tempfile::tempdir().expect("a temp dir");
    let [a, b, c] = ["a.txt", "b.txt", "c.txt"].map(|n| dir.path().join(n));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(
        crate::place::Place::Folder(dir.path().to_path_buf()),
        &mut ctx,
    );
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
    assert_eq!(p.title(), "b.txt Properties");
}

/// Change... whose look at the file's type lands after another file's sheet replaced its sheet
/// raises no chooser, as the sheet that asked for it is gone.
#[test]
fn a_change_landing_after_its_sheet_was_replaced_raises_no_chooser() {
    use reprisekit::controls::form;
    use reprisekit::controls::propsheet::Event as Sheet;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(
        crate::place::Place::Folder(dir.path().to_path_buf()),
        &mut ctx,
    );
    sheet_up(&mut ex, &a, &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let writing = gate.write().expect("lock");
    press_held(
        &mut ex,
        Sheet::Page(0, form::Event::Pressed(CHANGE)),
        &gate,
        &mut ctx,
    );
    sheet_up(&mut ex, &b, &mut ctx);
    drop(writing);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
    assert!(ex.dialog().is_none(), "no chooser over b.txt's sheet");
}

/// Choose Picture... opens the file dialog over the sheet; the picture picked lights Apply and
/// Restore Default, and Apply keeps it in the folder's .directory, relative inside the folder.
/// Restore Default and OK take it off again.
#[test]
fn choose_picture_gives_a_folder_its_picture_and_restore_default_clears_it() {
    use crate::place::Place;
    use crate::props_picture::PICTURE_BROWSE;
    use reprisekit::controls::filesheet::{CHOOSE_PICTURE, RESTORE_PICTURE};
    use reprisekit::controls::form;
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    sheet_up(&mut ex, &sub, &mut ctx);
    let enabled = |ex: &crate::Explorer, id: &str| {
        let page = &ex.props.as_ref().expect("the sheet").sheet.pages[2];
        matches!(
            page.item(id).map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        )
    };
    assert!(enabled(&ex, CHOOSE_PICTURE));
    assert!(!enabled(&ex, RESTORE_PICTURE), "no picture yet");

    let page = |ev| reprisekit::controls::propsheet::Event::Page(2, ev);
    ex.props_outcome(page(form::Event::Pressed(CHOOSE_PICTURE)), &mut ctx);
    assert!(ex.picture_browse().is_some(), "the file dialog is up");
    assert!(
        ex.children()
            .iter()
            .any(|c| c.id == PICTURE_BROWSE && c.modal)
    );
    assert_eq!(ex.parent_of(PICTURE_BROWSE), PROPS, "over the sheet");
    ex.picture_browse_event(repriseapp::Event::CloseRequest, &mut ctx);
    assert!(ex.picture_browse().is_none(), "its close box cancels it");

    ex.picture_chosen(Some(sub.join("pics/cover.png")), &mut ctx);
    assert!(ex.props.as_ref().is_some_and(|p| p.dirty()), "Apply lights");
    assert!(enabled(&ex, RESTORE_PICTURE));
    ex.props_outcome(reprisekit::controls::propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    let entry = std::fs::read_to_string(sub.join(".directory")).expect("written");
    assert_eq!(entry, "[Desktop Entry]\nX-Reprise-Picture=pics/cover.png\n");
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.props
            .as_ref()
            .is_some_and(|p| p.info.own_picture.is_some())
    });
    assert!(
        enabled(&ex, RESTORE_PICTURE),
        "the sheet read again shows it"
    );

    ex.props_outcome(page(form::Event::Pressed(RESTORE_PICTURE)), &mut ctx);
    assert!(!enabled(&ex, RESTORE_PICTURE));
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(reprisefs::meta::folder_picture(&sub), None);
    assert!(!sub.join(".directory").exists(), "nothing left, no file");
}

#[test]
fn a_folder_without_write_access_says_so_and_keeps_its_picture() {
    use crate::place::Place;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let entry = "[Desktop Entry]\nX-Reprise-Picture=a.png\n";
    std::fs::write(sub.join(".directory"), entry).expect("write");
    std::fs::set_permissions(&sub, PermissionsExt::from_mode(0o555)).expect("chmod");
    // Root writes through the mode bits.
    if std::fs::write(sub.join("probe"), "").is_ok() {
        return;
    }
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    sheet_up(&mut ex, &sub, &mut ctx);
    ex.picture_chosen(Some(dir.path().join("b.png")), &mut ctx);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    std::fs::set_permissions(&sub, PermissionsExt::from_mode(0o755)).expect("chmod");
    assert!(
        matches!(
            ex.dialog(),
            Some(crate::dialogs::Dialog::Message { text, .. })
                if text == "You do not have permission to change the picture of sub."
        ),
        "the error box is up"
    );
    assert!(ex.props.is_some(), "the sheet stays open");
    assert_eq!(
        std::fs::read_to_string(sub.join(".directory")).expect("kept"),
        entry
    );
}

/// A folder whose picture is a named pipe opens its sheet without reading the picture, and
/// Restore Default takes the picture off.
#[test]
fn a_folder_whose_picture_never_answers_opens_its_sheet_at_once() {
    use crate::place::Place;
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let fifo = dir.path().join("pipe.png");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo pipe.png");
    let entry = format!("[Desktop Entry]\nX-Reprise-Picture={}\n", fifo.display());
    std::fs::write(sub.join(".directory"), entry).expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    sheet_up(&mut ex, &sub, &mut ctx);
    let p = ex.props.as_ref().expect("the sheet");
    assert_eq!(p.info.own_picture.as_deref(), Some(fifo.as_path()));
    ex.picture_chosen(None, &mut ctx);
    ex.props_outcome(reprisekit::controls::propsheet::Event::Ok, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(reprisefs::meta::folder_picture(&sub), None);
}

#[test]
fn a_drives_facts_are_its_kind_file_system_and_space() {
    use reprisefs::props::format_size;
    let d = reprisefs::places::Drive {
        mount: PathBuf::from("/run/media/u/STICK"),
        device: "/dev/sdb1".into(),
        fs: "vfat".into(),
        label: Some("STICK".into()),
        removable: true,
        optical: false,
        total: 64 << 20,
        free: 44 << 20,
        used: 16 << 20,
        twin: false,
    };
    let f = crate::props_dialog::drive_facts(&d);
    assert_eq!(f.type_name, "Removable Disk");
    assert_eq!(f.file_system, "FAT");
    assert_eq!(
        f.used,
        format_size(16 << 20),
        "the root's reserve is not used"
    );
    assert_eq!(f.free, format_size(44 << 20));
    assert_eq!(f.capacity, format_size(64 << 20));
    assert_eq!(f.space, (16 << 20, 64 << 20));
    assert_eq!(f.device, "/dev/sdb1");

    let unread = reprisefs::places::Drive {
        total: 0,
        free: 0,
        ..d
    };
    let f = crate::props_dialog::drive_facts(&unread);
    assert_eq!(
        [f.used, f.free, f.capacity],
        ["", "", ""],
        "no size, no space rows"
    );
}

/// An unmounted volume's row opens a drive sheet from UDisks2's facts alone, its device unread:
/// size, file system and device, no space and no pie, and Eject on a removable drive.
#[test]
fn an_unmounted_volumes_sheet_is_a_drive_sheet_without_space() {
    use crate::place::Place;
    use reprisefs::udisks::{Disk, Snapshot, Volume};
    let device = "/dev/sdz1".to_string();
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Computer, &mut ctx);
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
        disks: vec![Disk {
            path: "/drives/stick".into(),
            removable: true,
            ..Default::default()
        }],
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
    assert_eq!(p.title(), format!("STICK ({device}) Properties"));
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
    assert!(page.item("pie").is_none(), "no pie");
    assert!(
        page.item(filesheet::EJECT).is_some(),
        "Eject on a removable drive"
    );
    assert_eq!(p.volume.as_ref(), Some(&stick));
    assert_eq!(p.new_name(), Ok(None), "nothing renames the device file");
    assert!(!p.dirty());

    let base = ex.volumes.clone();
    let snap = |volumes: Vec<Volume>| Snapshot {
        volumes,
        ..base.clone()
    };
    let mounted = Volume {
        mounts: vec!["/run/media/u/STICK".into()],
        ..stick.clone()
    };
    ex.volumes_changed(snap(vec![mounted]), &mut ctx);
    assert!(
        ex.props.is_none(),
        "a mount closes the unmounted volume's sheet"
    );

    ex.volumes_changed(snap(vec![stick]), &mut ctx);
    let i = (ex.items.iter())
        .position(|it| it.path == std::path::Path::new(&device))
        .expect("the volume's row");
    ex.sv.selection.set_only(Some(i));
    ex.properties(&mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_some(), "the sheet again");
    ex.volumes_changed(snap(Vec::new()), &mut ctx);
    assert!(ex.props.is_none(), "a volume pulled out closes its sheet");
}

#[test]
fn a_locked_volumes_sheet_says_its_file_system_is_encrypted() {
    use crate::place::Place;
    use reprisefs::udisks::{Disk, Snapshot, Volume};
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Computer, &mut ctx);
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
        disks: vec![Disk {
            path: "/drives/stick".into(),
            removable: true,
            ..Default::default()
        }],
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

/// A mounted disk image without a label is named by its file on its sheet, as its row in
/// Computer names it, with the space read at its mount; a cleared label names it so again.
#[test]
fn a_mounted_images_sheet_is_named_as_its_row_in_computer() {
    use crate::place::Place;
    use reprisefs::udisks::{Image, Snapshot, Volume};
    let dir = tempfile::tempdir().expect("a folder to read for the mount");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Computer, &mut ctx);
    let image = Volume {
        path: "/block/loop0".into(),
        device: "/dev/loop0".into(),
        fs_type: "vfat".into(),
        uuid: "uuid-image".into(),
        size: 64 << 20,
        filesystem: true,
        mounts: vec!["/run/media/u/K6C".into()],
        image: Some(Image {
            file: "/home/u/k6c.img".into(),
            loop_path: "/block/loop0".into(),
        }),
        ..Default::default()
    };
    let snap = Snapshot {
        volumes: vec![image],
        ..Default::default()
    };
    ex.volumes_changed(snap, &mut ctx);
    let read = reprisefs::places::Drive {
        mount: "/run/media/u/K6C".into(),
        device: "/dev/loop0".into(),
        fs: "vfat".into(),
        label: None,
        removable: true,
        optical: false,
        total: 64 << 20,
        free: 60 << 20,
        used: 4 << 20,
        twin: false,
    };

    ex.open_drive_sheet(dir.path(), read, &mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_ref().expect("the sheet");
    assert_eq!(p.title(), "k6c.img Properties");
    assert_eq!(row_value(&ex, "v_free"), format_size(60 << 20));
    assert_eq!(
        ex.drive_labelled("").map(|d| d.name()).as_deref(),
        Some("k6c.img")
    );
}

/// The root's sheet is the drive's: its space without a walk of the files on it, and nothing to
/// rename.
#[test]
fn the_roots_sheet_is_a_drive_sheet_that_walks_nothing() {
    use crate::place::Place;
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Computer, &mut ctx);

    ex.open_properties(Path::new("/"), "/", "/", &mut ctx);
    ex.finish_puts(&mut ctx);
    let p = ex.props.as_ref().expect("the sheet");
    let page = p.general();
    assert!(page.item("v_fs").is_some() && page.item("v_capacity").is_some());
    assert!(page.item("v_has").is_none(), "no Contains row");
    assert!(
        matches!(
            page.item(NAME).map(|i| &i.control),
            Some(Control::Label { .. })
        ),
        "the name is no field"
    );
    assert!(
        page.item(filesheet::EJECT).is_none(),
        "no Eject on a fixed disk"
    );
    assert_eq!(
        p.drive.as_ref().map(|d| d.mount.as_path()),
        Some(Path::new("/"))
    );
    assert_eq!(p.info.contains, None, "no walk ran");
    assert!(!p.dirty());
}

/// A drive sheet over `volume`, its name field holding the label it opened with.
pub(crate) fn drive_sheet(volume: reprisefs::udisks::Volume, label: &str) -> Props {
    use reprisekit::controls::filesheet::{DRIVE_SHEET_H, DriveFacts, drive_page};
    let mut p = props(info(true));
    let facts = DriveFacts {
        label: Some(label.into()),
        ..Default::default()
    };
    let page = drive_page(&facts, "USB Drive", None);
    p.sheet = PropSheet::new(&["General"], vec![page], (SHEET_W, DRIVE_SHEET_H));
    let drive = reprisefs::places::Drive {
        mount: PathBuf::from("/run/media/u/STICK"),
        device: "/dev/sdz1".into(),
        fs: "vfat".into(),
        label: Some(label.into()),
        removable: true,
        optical: false,
        total: 0,
        free: 0,
        used: 0,
        twin: false,
    };
    p.caption = drive.name();
    p.drive = Some(drive);
    p.volume = Some(volume.clone());
    p.relabel = Some(volume);
    p.opened_name = label.into();
    p.opened_read_only = reprisekit::controls::filesheet::read_only(p.general());
    p
}

/// Types `text` into the sheet's name field.
pub(crate) fn type_name(p: &mut Props, text: &str) {
    if let Some(Item {
        control: Control::Edit { edit, .. },
        ..
    }) = p.sheet.open_mut().item_mut(NAME)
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
    assert!(p.dirty(), "Apply lights");
    assert_eq!(p.new_name(), Ok(None), "the mount folder keeps its name");
    p.labelling = true;
    assert_eq!(
        p.label_move(),
        None,
        "nothing to apply while a label is written"
    );
    p.labelling = false;
    p.relabel = None;
    assert_eq!(
        p.label_move(),
        None,
        "a drive that takes no label moves none"
    );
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
    use crate::place::Place;
    use reprisekit::controls::filesheet::ICON_PX;
    use reprisekit::controls::form::Control;
    let dir = tempfile::tempdir().expect("a temp dir");
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    ctx.theme = ctx.theme.with_text_size(200);
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.open_properties(&f, "a.txt", "a.txt", &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
    let p = ex.props.as_ref().expect("the sheet is up");
    let want = ctx.forms().text.icon(ICON_PX) * ctx.icons.scale();
    match p.sheet.pages[0].item("icon").map(|i| &i.control) {
        Some(Control::Picture {
            canvas: Some(c), ..
        }) => {
            assert_eq!((c.width as i32, c.height as i32), (want, want));
        }
        _ => panic!("the General page shows the file's icon"),
    }
}

#[test]
fn a_broken_links_sheet_marks_its_icon_and_finds_no_target() {
    use crate::place::Place;
    use reprisekit::controls::form::Control;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("there.txt"), "a").expect("write");
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let mut sheet = |name: &str, to: &str| {
        let link = dir.path().join(name);
        std::os::unix::fs::symlink(to, &link).expect("symlink");
        ex.open_properties(&link, name, name, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
        let p = ex.props.take().expect("the sheet is up");
        let icon = |page: usize| match p.sheet.pages[page].item("icon").map(|i| &i.control) {
            Some(Control::Picture {
                canvas: Some(c), ..
            }) => c.clone(),
            _ => panic!("page {page} shows the link's icon"),
        };
        let kind = match p.sheet.pages[1].item("sc_type").map(|i| &i.control) {
            Some(Control::Label { text, .. }) => text.clone(),
            _ => panic!("the Shortcut page has a Target type"),
        };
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
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).expect("chmod");
}

fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::MetadataExt;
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
    use reprisekit::controls::filesheet::{ALLOW_GROUP, ALLOW_OTHERS, set_read_only};
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("Budget.txt");
    std::fs::write(&file, "1").expect("write");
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
    let others = |access| {
        Some(Change {
            others: Some(access),
            group: None,
        })
    };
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
    use reprisekit::controls::filesheet::{ALLOW_GROUP, ALLOW_INSIDE, ALLOW_OTHERS};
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
    let change = moves
        .allow
        .as_ref()
        .map(|a| (a.change.group, a.change.others));
    assert_eq!(change, Some((None, Some(Access::Open))));
    let w = reprisefs::props::write_set(paths.to_vec(), moves, None, false);
    assert!(
        w.failed.is_empty() && w.allowed.len() == 1,
        "one had it already"
    );
    assert_eq!(paths.each_ref().map(|p| mode_of(p)), [0o664, 0o644]);
    p.general_mut().set_combo(ALLOW_OTHERS, 0);
    p.follow_rights();
    assert!(
        p.attrs().allow.is_none(),
        "the row of what differs changes nothing"
    );
}

#[test]
fn a_folders_choice_goes_to_everything_inside_on_a_job_and_undo_takes_it_back() {
    use crate::place::Place;
    use reprisekit::controls::filesheet::{ALLOW_INSIDE, ALLOW_OTHERS};
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.path().join("Reports");
    let file = full.join("2026/plan.txt");
    std::fs::create_dir_all(full.join("2026")).expect("mkdir");
    std::fs::write(&file, "1").expect("write");
    let all = [full.clone(), full.join("2026"), file];
    let modes = || all.each_ref().map(|p| mode_of(p));
    all.iter().for_each(|p| with_mode(p, 0o700));
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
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
    p.general_mut()
        .set_check_state(ALLOW_INSIDE, CheckState::On);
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
fn a_file_that_took_the_name_while_the_sheet_was_up_gets_no_choice() {
    use crate::place::Place;
    use reprisekit::controls::filesheet::ALLOW_OTHERS;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (plan, diary) = (dir.path().join("plan.txt"), dir.path().join("diary.txt"));
    for path in [&plan, &diary] {
        std::fs::write(path, "1").expect("write");
        with_mode(path, 0o600);
    }
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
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
    assert_eq!(
        *text,
        "Cannot change plan.txt: another item has this name now"
    );
    let p = ex.props.as_ref().expect("the sheet, read again");
    assert_eq!(p.general().combo_selected(ALLOW_OTHERS), Some(NO_ACCESS));
}

#[test]
fn a_change_undo_has_no_room_for_asks_first_and_then_goes_without() {
    use crate::place::Place;
    use reprisekit::controls::{dlgtemplate, form};
    let dir = tempfile::tempdir().expect("a temp dir");
    let full = dir.path().join("Reports");
    std::fs::create_dir(&full).expect("mkdir");
    std::fs::write(full.join("plan.txt"), "1").expect("write");
    let modes = || [&full, &full.join("plan.txt")].map(|p| mode_of(p));
    with_mode(&full, 0o700);
    with_mode(&full.join("plan.txt"), 0o600);
    let mut ctx = crate::tests::test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let change = Change {
        others: Some(Access::Open),
        group: None,
    };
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
        assert_eq!(modes(), [0o700, 0o600], "nothing is changed yet");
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
    use reprisekit::controls::filesheet::ALLOW_OTHERS;
    // The test session's own.
    let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("a home folder"));
    let mut p = rights_sheet(&home);
    let lines = |p: &Props| match &p.general().item("v_folder").expect("the lines").control {
        Control::Lines(lines) => lines.len(),
        other => panic!("lines, not {other:?}"),
    };
    assert_eq!(lines(&p), 1);
    let rows = match &p.general().item(ALLOW_OTHERS).expect("the choice").control {
        Control::Combo(choice) => choice.items.len(),
        other => panic!("a drop-down, not {other:?}"),
    };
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
    use reprisekit::controls::filesheet::ALLOW_OTHERS;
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
    reprisefs::props::write_attrs(dir.path(), &moves, false).expect("written");
    std::fs::write(dir.path().join("list"), "milk").expect("a new file");
    assert_eq!(mode_of(&dir.path().join("list")) & 0o007, 0o006);
}
