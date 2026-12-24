use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use super::drives::{drive_tops, drive_trash_wants, read_drive_bin};
use super::layout::landing_cell;
use super::scan::{
    TRASH_MASK, home_trash_wants, keep_cells, listed, migrate_launcher_keys, migrate_system_keys,
    picture_wants, read_icons, remap, rereads_bins, watch_wants,
};
use super::select::{band_crop, band_strip, source_of};
use super::*;
use crate::desktop::Target;
use crate::dirwatch::Want;
use crate::outputset::MonitorId;
use crate::startmenu::MenuItem;
use reprisefs::dropdata::Mark;
use reprisefs::program::ScriptOpen;

#[test]
fn the_home_trash_watch_follows_its_folder() {
    let data = std::env::temp_dir().join(format!("reprise-bin-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    let root = data.join("Trash");
    let mut w = DirWatch::new().unwrap();
    w.sync(&home_trash_wants(&root));

    std::fs::write(data.join("recently-used.xbel"), "").unwrap();
    assert!(!w.drain(), "a file in the data folder: no rescan");
    std::fs::create_dir_all(root.join("files")).unwrap();
    assert!(w.drain(), "the trash made: rescan");
    w.sync(&home_trash_wants(&root));
    std::fs::write(root.join("files/a.txt"), "").unwrap();
    assert!(w.drain(), "a file trashed: rescan");

    let aside = data.join("Trash.bak");
    std::fs::rename(&root, &aside).unwrap();
    assert!(w.drain(), "the trash moved away: rescan");
    w.sync(&home_trash_wants(&root));
    std::fs::rename(&aside, &root).unwrap();
    assert!(w.drain(), "the trash moved back: rescan");
    w.sync(&home_trash_wants(&root));
    std::fs::remove_file(root.join("files/a.txt")).unwrap();
    assert!(w.drain(), "the bin emptied: rescan");

    let _ = std::fs::remove_dir_all(&data);
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_desktop_menu() {
    use reprisekit::controls::menu::{MenuLayout, MenuStyle, draw_menu};
    use reprisekit::raster::{Canvas, write_preview};
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::{FontConfig, Theme};
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let draw = |items: &[MenuItem], underline: bool| {
        let style =
            MenuStyle::context_for(&theme, items).fit(&text, items, theme.fonts.size_px, i32::MAX);
        let layout = MenuLayout::compute_styled(&style, items, usize::MAX);
        let mut c = Canvas::new(layout.width as u32, layout.height as u32);
        draw_menu(&mut c, &theme, &text, &layout, items, None, "", underline);
        c
    };
    write_preview(
        &draw(&desktop_menu(Pastable::Nothing, true, None, false).0, false),
        "desktopmenu-preview.png",
    );
    let places = [
        place_menu(desktop::Place::Documents, true, Some(false)).0,
        place_menu(desktop::Place::Computer, false, None).0,
        place_menu(desktop::Place::Home, true, Some(true)).0,
    ];
    let canvases: Vec<Canvas> = places.iter().map(|items| draw(items, true)).collect();
    let w: u32 = canvases.iter().map(|c| c.width + 8).sum();
    let h = canvases.iter().map(|c| c.height).max().unwrap_or(1);
    let mut all = Canvas::new(w, h);
    let mut x = 0;
    for c in &canvases {
        all.blit_canvas(x, 0, c);
        x += c.width as i32 + 8;
    }
    write_preview(&all, "placemenus-preview.png");
    for (name, items) in [
        (
            "folder-icon-menu",
            icon_menu(IconMenu {
                is_dir: true,
                ..Default::default()
            })
            .0,
        ),
        (
            "file-icon-menu",
            icon_menu(IconMenu {
                print: true,
                edit: true,
                ..Default::default()
            })
            .0,
        ),
    ] {
        write_preview(&draw(&items, false), &format!("{name}-preview.png"));
    }
}

#[test]
fn send_to_menu_greys_a_disabled_row() {
    let rows = reprisefs::sendto::rows(
        false,
        Some(PathBuf::from("/home/u/Documents")),
        &[PathBuf::from("/run/media/u/STICK")],
    );
    let (items, commands) = send_to_menu(&rows);
    assert_eq!(items.len(), 5);
    assert_eq!(commands[1], None, "no desktop folder, no Desktop row");
    assert_eq!(commands[3], Some(DesktopCommand::SendToDest(3)));
}

#[test]
fn mail_recipient_with_a_browser_for_mail_shows_why_in_a_box() {
    if !crate::harness::in_child(
        "desktopview::tests::mail_recipient_with_a_browser_for_mail_shows_why_in_a_box",
    ) {
        return;
    }
    let list = reprisefs::props::user_mimeapps().expect("a config home");
    std::fs::create_dir_all(list.parent().expect("a config home")).expect("mkdir");
    let text = "[Default Applications]\nx-scheme-handler/mailto=firefox.desktop\n";
    std::fs::write(&list, text).expect("write");
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let entry = "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox %u\n\
                 Categories=Network;WebBrowser;\nMimeType=x-scheme-handler/mailto;\n";
    let id = "firefox.desktop".parse().expect("an id");
    h.state.app_index = vec![reprisefs::apps::parse_desktop(entry, &id).expect("Firefox")];
    h.state.mail(&[PathBuf::from("/d/a.png")]);
    let texts: Vec<&str> = (h.state.dialogs.views.iter())
        .map(|v| v.dialog.text.as_str())
        .collect();
    assert_eq!(
        texts,
        [
            "The default mail program, Firefox, is a web browser, which cannot attach files. \
             Choose a mail program in Default Programs, then try again."
        ]
    );
}

fn file(name: &str) -> DesktopEntry {
    let path = PathBuf::from("/d").join(name);
    DesktopEntry {
        name: name.into(),
        label: name.into(),
        icon: "text-x-generic".into(),
        target: Target::Open(path.clone()),
        path,
        shortcut: false,
        broken: false,
        kind: desktop::Kind::File,
        is_dir: false,
        allow_launching: false,
        picture: None,
        zip: None,
        facts: Default::default(),
    }
}

/// So drops, menus and the first draw ask neither the folders nor the files again.
#[test]
fn a_desktop_read_marks_folders_and_decodes_their_icon_files() {
    let dir = std::env::temp_dir().join(format!("reprise-desk-read-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Art")).unwrap();
    std::fs::write(dir.join("notes.txt"), "").unwrap();
    std::os::unix::fs::symlink(dir.join("Art"), dir.join("Art link")).unwrap();
    let pic = dir.join(".cover.png");
    image::RgbaImage::from_pixel(64, 64, image::Rgba([0x20, 0xa0, 0x40, 0xff]))
        .save(&pic)
        .unwrap();
    reprisefs::meta::set_folder_icon(&dir.join("Art"), pic.to_str()).unwrap();
    let entries = read_icons(
        &dir,
        &apps::MimeDb::empty(),
        &BTreeMap::new(),
        &[],
        true,
        (reprisefs::names::Extensions::Hide, false),
        false,
    );
    let dirs: Vec<(&str, bool)> = entries
        .iter()
        .map(|e| (e.name.as_str(), e.is_dir))
        .collect();
    assert_eq!(
        dirs,
        [("Art", true), ("Art link", true), ("notes.txt", false)]
    );
    let art = std::sync::Arc::new(iconfiles::IconReads::default()).read(&entries, &[32], None);
    assert_eq!(art.len(), 1, "one file for the folder and its link");
    assert_eq!(art[0].0, pic.to_str().unwrap());
    let decoded = art[0].2.as_ref().expect("the picture");
    assert_eq!((decoded.width, decoded.get(8, 8)), (32, 0xff20_a040));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_system_icons_list_with_the_desktop_files_off() {
    let system_icons: Vec<String> = ["documents", "recycle-bin"].map(String::from).into();
    let system = |name: &str| match name {
        "recycle-bin" => Some(desktop::recycle_bin(PathBuf::from("/t/files"), true)),
        _ => desktop::place(name),
    };
    let names = |entries: &[DesktopEntry]| -> Vec<String> {
        entries.iter().map(|e| e.label.clone()).collect()
    };
    let off = listed(&system_icons, false, system, || {
        panic!("the folder is not read with its files off")
    });
    assert_eq!(names(&off), ["Documents", "Recycle Bin"]);
    let on = listed(&system_icons, true, system, || vec![file("a.txt")]);
    assert_eq!(names(&on), ["Documents", "Recycle Bin", "a.txt"]);

    let dir = Path::new("/home/u/Desktop");
    let watched = |files: bool| -> Vec<PathBuf> {
        watch_wants(dir, files, &[])
            .into_iter()
            .map(|w| w.dir)
            .collect()
    };
    assert_eq!(watched(false), Vec::<PathBuf>::new(), "nothing to watch");
    assert_eq!(
        watched(true),
        [dir.to_path_buf(), PathBuf::from("/home/u")],
        "the folder and its parent"
    );
}

#[test]
fn a_stamped_picture_is_watched_for_its_file_alone() {
    let pictured = |name: &str, stamp: bool| DesktopEntry {
        picture: Some(desktop::FolderPicture {
            path: PathBuf::from("/d").join(name).join("cover.png"),
            stamp: stamp.then_some((std::time::UNIX_EPOCH, (0, 0), 3)),
            whole: false,
        }),
        ..file(name)
    };
    let entries = [
        pictured("Trip", true),
        pictured("Away", false),
        file("a.txt"),
    ];
    let watched: Vec<(PathBuf, Vec<std::ffi::OsString>)> = (picture_wants(&entries).into_iter())
        .map(|w| (w.dir, w.only))
        .collect();
    assert_eq!(
        watched,
        [(PathBuf::from("/d/Trip"), vec!["cover.png".into()])]
    );
}

#[test]
fn a_drive_bin_read_watches_the_bins_there_and_says_whether_one_holds_something() {
    let t = std::env::temp_dir().join(format!("reprise-drive-bins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&t);
    let (stick, card) = (t.join("STICK"), t.join("CARD"));
    std::fs::create_dir_all(&card).unwrap();
    let bins = reprisefs::trash::Bins::new(t.join("home"), vec![stick.clone(), card.clone()]);
    let bin = stick.join(format!(".Trash-{}", bins.uid));
    std::fs::create_dir_all(bin.join("files")).unwrap();
    std::fs::write(bin.join("files/a.txt"), "").unwrap();
    assert_eq!(drive_tops(&bins), [stick.clone(), card.clone()]);
    let (wants, full) = read_drive_bin(&bins, &stick);
    let dirs: Vec<PathBuf> = wants.into_iter().map(|w| w.dir).collect();
    assert_eq!(dirs, [stick.clone(), bin.join("files"), bin.clone()]);
    assert!(full, "a.txt is in STICK's bin");
    let (wants, full) = read_drive_bin(&bins, &card);
    let dirs: Vec<PathBuf> = wants.into_iter().map(|w| w.dir).collect();
    assert_eq!((dirs, full), (vec![card], false), "CARD has no bin");
    std::fs::remove_file(bin.join("files/a.txt")).unwrap();
    assert!(!read_drive_bin(&bins, &stick).1, "STICK's bin is empty");
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_file_trashed_between_the_drive_bin_read_and_its_watch_reads_the_bins_again() {
    let t = std::env::temp_dir().join(format!("reprise-drive-bin-gap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&t);
    let stick = t.join("STICK");
    let bins = reprisefs::trash::Bins::new(t.join("home"), vec![stick.clone()]);
    let bin = stick.join(format!(".Trash-{}", bins.uid));
    std::fs::create_dir_all(bin.join("files")).unwrap();
    let now = std::time::Instant::now();
    let mut drives = DriveBins::default();
    let id = drives.start(now).unwrap();
    drives.land(id, vec![stick.clone()]);
    let (wants, full) = read_drive_bin(&bins, &stick);
    drives.land_drive(stick.clone(), id, wants.clone(), full);
    assert!(!drives.full, "the read finds STICK's bin empty");

    let mut w = DirWatch::new().unwrap();
    let adds = w.plan(&wants);
    let sent = w.send(adds.each());
    std::fs::write(bin.join("files/a.txt"), "").unwrap();
    let landed: Vec<_> = (sent.into_iter())
        .map(|(dir, add)| w.land(&dir, add.run()))
        .collect();
    assert!(
        landed.iter().all(|l| l.grew && !l.hit),
        "no event reports a.txt, only its folders newly watched"
    );
    assert!(landed.into_iter().all(rereads_bins));

    let id = drives.start(now).unwrap();
    drives.land(id, vec![stick.clone()]);
    let (wants, full) = read_drive_bin(&bins, &stick);
    assert!(
        drives.land_drive(stick, id, wants, full),
        "the read again changes the bins"
    );
    assert!(drives.full, "a.txt is in STICK's bin");
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn one_drive_list_read_runs_at_a_time_and_one_asked_for_meanwhile_reads_again() {
    let now = std::time::Instant::now();
    let mut bins = DriveBins::default();
    let first = bins.start(now).unwrap();
    assert_eq!(bins.start(now), None, "a read is under way");
    assert_eq!(
        bins.land(first, Vec::new()),
        (false, true, Vec::new()),
        "a read was asked for meanwhile"
    );
    let second = bins.start(now).unwrap();
    assert_eq!(bins.land(second, Vec::new()), (false, false, Vec::new()));
}

#[test]
fn a_drive_that_never_answers_keeps_its_one_read_and_the_others_still_land() {
    let want = |d: &str| Want {
        dir: PathBuf::from(d),
        mask: TRASH_MASK,
        only: Vec::new(),
    };
    let (a, b) = (PathBuf::from("/media/A"), PathBuf::from("/media/B"));
    let now = std::time::Instant::now();
    let mut bins = DriveBins::default();
    let first = bins.start(now).unwrap();
    let (changed, _, read) = bins.land(first, vec![a.clone(), b.clone()]);
    assert!(!changed);
    assert_eq!(read, [a.clone(), b.clone()]);
    assert!(bins.land_drive(b.clone(), first, vec![want("/media/B/.Trash-1000")], true));
    assert!(bins.full, "B's bin holds something while A never answers");
    assert_eq!(bins.wants, [want("/media/B/.Trash-1000")]);
    let id = bins.start(now).unwrap();
    let (_, _, read) = bins.land(id, vec![a.clone(), b.clone()]);
    assert_eq!(read, std::slice::from_ref(&b), "A's read is still out");
    assert!(bins.land_drive(a.clone(), first, vec![want("/media/A")], false));
    assert_eq!(bins.wants, [want("/media/A"), want("/media/B/.Trash-1000")]);
    let last = bins.start(now).unwrap();
    let (changed, _, _) = bins.land(last, vec![a.clone()]);
    assert!(changed && !bins.full, "B was ejected");
    assert!(
        !bins.land_drive(b, id, Vec::new(), true),
        "an answer from B is dropped"
    );
}

#[test]
fn a_drive_mounted_again_where_a_stuck_one_left_is_read_afresh() {
    let want = |d: &str| Want {
        dir: PathBuf::from(d),
        mask: TRASH_MASK,
        only: Vec::new(),
    };
    let a = PathBuf::from("/media/A");
    let now = std::time::Instant::now();
    let mut bins = DriveBins::default();
    let stuck = bins.start(now).unwrap();
    assert_eq!(
        bins.land(stuck, vec![a.clone()]).2,
        std::slice::from_ref(&a)
    );
    let gone = bins.start(now).unwrap();
    assert_eq!(bins.land(gone, Vec::new()).2, Vec::<PathBuf>::new());
    let back = bins.start(now).unwrap();
    let (_, _, read) = bins.land(back, vec![a.clone()]);
    assert_eq!(read, std::slice::from_ref(&a), "the new A is read");
    assert!(
        !bins.land_drive(a.clone(), stuck, vec![want("/media/A/old")], true),
        "the old A's late answer is dropped"
    );
    assert!(bins.land_drive(a.clone(), back, vec![want("/media/A/.Trash-1000")], true));
    assert_eq!(bins.wants, [want("/media/A/.Trash-1000")]);
    assert!(bins.full);
}

#[test]
fn a_drive_top_the_user_cannot_read_is_not_watched() {
    use std::os::unix::fs::PermissionsExt;
    let top = std::env::temp_dir().join(format!("reprise-drive-tops-{}", std::process::id()));
    let (open, shut) = (top.join("open"), top.join("shut"));
    std::fs::create_dir_all(&open).unwrap();
    std::fs::create_dir_all(&shut).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o300)).unwrap();
    struct Cleanup(PathBuf, PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.1, std::fs::Permissions::from_mode(0o700));
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(top.clone(), shut.clone());
    let bins = reprisefs::trash::Bins::new(top.join("home"), vec![open.clone(), shut]);
    let dirs: Vec<PathBuf> = drive_tops(&bins)
        .iter()
        .flat_map(|top| drive_trash_wants(&bins, top))
        .map(|w| w.dir)
        .collect();
    assert_eq!(dirs, [open]);
}

#[test]
fn a_set_command_takes_the_clicked_icon_first_then_the_rest() {
    let docs = desktop::place("documents").unwrap();
    let bin = desktop::recycle_bin(PathBuf::from("/t/files"), true);
    let entries = vec![docs, file("a.txt"), file("b.txt"), bin];
    assert_eq!(
        aimed_in(&entries, &[0, 1, 2, 3], 2, false),
        vec![2, 0, 1, 3]
    );
    // Cut, Copy and Send To leave the places and the bin out of the rest.
    assert_eq!(aimed_in(&entries, &[0, 1, 2, 3], 2, true), vec![2, 1]);
    // A place clicked in the set still takes itself.
    assert_eq!(aimed_in(&entries, &[0, 1], 0, true), vec![0, 1]);
    // An index past the entries (a rescan shrank them) is dropped.
    assert_eq!(aimed_in(&entries, &[1, 9], 1, false), vec![1]);
}

#[test]
fn cell_key_owned_copy_matches_its_borrowed_key_until_the_caret_blinks() {
    let (label, text) = (String::from("Notes"), String::from("Notes"));
    let key = |on| CellKey {
        label: Cow::Borrowed(&label),
        icon: Cow::Borrowed("text-x-generic"),
        picture: None,
        shortcut: false,
        broken: false,
        cell: Rect::default(),
        target: crate::raster::Target::plain(1),
        mark: reprisekit::look::widgets::item::Mark {
            selected: true,
            ..Default::default()
        },
        cut: false,
        editing: Some((
            Cow::Borrowed(text.as_str()),
            0..5,
            5,
            crate::textedit::Caret::new(true, on),
        )),
        preedit: None,
        room: Some(Rect::new(0, 0, 800, 570)),
    };
    let stored: CellKey<'static> = key(true).into_owned();
    assert!(matches!(stored.label, Cow::Owned(_)));
    assert!(stored == key(true));
    assert!(stored != key(false));
    let composing = CellKey {
        preedit: reprisekit::textedit::Preedit::new("ni".into(), 2, 2),
        ..key(true)
    };
    assert!(stored != composing, "a preedit redraws the box");
}

#[test]
fn remap_follows_the_file_and_drops_a_gone_entry() {
    let entry = |name: &str| DesktopEntry {
        name: name.into(),
        label: name.into(),
        icon: "text-x-generic".into(),
        target: Target::Open(PathBuf::from(name)),
        path: PathBuf::from(name),
        shortcut: false,
        broken: false,
        kind: desktop::Kind::File,
        is_dir: false,
        allow_launching: false,
        picture: None,
        zip: None,
        facts: Default::default(),
    };
    let bin = DesktopEntry {
        kind: desktop::Kind::RecycleBin,
        ..entry("Recycle Bin")
    };
    let old = [entry("b.txt"), entry("c.txt"), bin.clone()];
    let new = [bin, entry("a.txt"), entry("b.txt")];
    assert_eq!(
        remap(&old, &new),
        [Some(2), None, Some(0)],
        "b.txt moves to row 2, c.txt is gone, the bin moves to row 0"
    );
}

#[test]
fn a_late_answer_never_takes_a_cell_an_icon_landed_in_meanwhile() {
    let plain = |name: &str| DesktopEntry {
        name: name.into(),
        label: name.into(),
        icon: "folder".into(),
        target: Target::Open(PathBuf::from(name)),
        path: PathBuf::from(name),
        shortcut: false,
        broken: false,
        kind: desktop::Kind::File,
        is_dir: true,
        allow_launching: false,
        picture: None,
        zip: None,
        facts: Default::default(),
    };
    let area = Rect::new(0, 0, 800, 600);
    let square = desktop::Cell::square(desktop::CELL);
    let at = |c: (i32, i32)| desktop::cell_rect(square, area, c.0, c.1);
    let entries = [plain("New Folder")];
    let cells = [at((2, 1))];
    assert_eq!(
        landing_cell(
            square,
            area,
            &entries,
            &cells,
            &[],
            &HashSet::new(),
            "report.pdf",
            (2, 1)
        ),
        (2, 2),
        "the paste goes to the next free cell"
    );
    assert_eq!(
        landing_cell(
            square,
            area,
            &entries,
            &cells,
            &[],
            &HashSet::new(),
            "New Folder",
            (2, 1)
        ),
        (2, 1),
        "an icon is not in its own way"
    );
    assert_eq!(
        landing_cell(
            square,
            area,
            &[],
            &[],
            &[(2, 1)],
            &HashSet::new(),
            "report.pdf",
            (2, 1)
        ),
        (2, 2),
        "a cell landed in before the read shows it is taken"
    );
    assert_eq!(
        landing_cell(
            square,
            area,
            &entries,
            &cells,
            &[],
            &HashSet::new(),
            "report.pdf",
            (4, 0)
        ),
        (4, 0)
    );
    assert_eq!(
        landing_cell(
            square,
            area,
            &[],
            &[],
            &[],
            &HashSet::from([(4, 0)]),
            "report.pdf",
            (4, 0)
        ),
        (4, 1),
        "a widget's cell is taken"
    );
}

#[test]
fn an_answer_lands_in_the_column_and_row_it_was_asked_for_after_the_grid_grew() {
    let area = Rect::new(0, 0, 800, 600);
    let big = desktop::Cell::grown(reprisekit::theme::TextUnits::new(22, 11));
    let land = |landed: &[(i32, i32)], name, wanted| {
        landing_cell(big, area, &[], &[], landed, &HashSet::new(), name, wanted)
    };
    assert_eq!(land(&[], "report.pdf", (4, 2)), (4, 2));
    assert_eq!(
        land(&[(4, 2)], "notes.txt", (4, 2)),
        (4, 3),
        "an answer landed before the grid grew still claims its cell"
    );
    assert_eq!(
        land(&[], "late.txt", (20, 3)),
        (4, 3),
        "a cell past the five columns lands in the last column, same row"
    );
}

/// Six icons saved as 100% cells down column 0 convert to 116x95 cells, the column packed; the new
/// key is written next to the old one.
#[test]
fn old_saved_cells_at_150_percent_text_convert_to_the_cells_they_showed_in() {
    let dir = crate::harness::scratch().join("desktop-old-cells");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Desktop")).unwrap();
    let state = dir.join("state.toml");
    crate::state::OWN_PATH.set(Some(state.clone()));
    let names = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt"];
    let mut old = String::from("[desktop_positions]\n");
    for (r, n) in names.iter().enumerate() {
        std::fs::write(dir.join("Desktop").join(n), "").unwrap();
        old += &format!("\"{n}\" = [0, {r}]\n");
    }
    std::fs::write(&state, &old).unwrap();
    let config = crate::config::Config::parse("[accessibility]\ntext_size = 150\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let grid = h.state.desktop_grid();
    assert_eq!((grid.w, grid.h), (116, 95));
    create(
        &mut h.state,
        dir.join("Desktop"),
        crate::state::load(),
        None,
    );
    h.state.rescan_desktop();
    let column: Vec<(i32, i32)> = (0..6).map(|r| (0, r)).collect();
    let view = h.state.desktop.as_ref().unwrap();
    let area = h.state.desktop_area();
    let laid: Vec<(i32, i32)> = (names.iter())
        .map(|n| view.cells[icon(&h, n)])
        .map(|r| desktop::cell_at(grid, area, r.x, r.y))
        .collect();
    assert_eq!(
        laid, column,
        "the icons stay where the older build drew them"
    );
    crate::state::flush();
    let back = crate::state::load_from(&state);
    let saved: Vec<(i32, i32)> = names
        .iter()
        .map(|n| back.desktop_cells.as_ref().unwrap()[*n])
        .collect();
    assert_eq!(saved, column, "saved as the cells they stand in");
    assert_eq!(
        back.desktop_positions["f.txt"],
        (0, 5),
        "the old key is left for an older build"
    );
    assert_eq!(
        back.desktop_cells_from,
        Some(crate::state::positions_stamp(&back.desktop_positions))
    );
    crate::state::OWN_PATH.set(None);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn icons_past_the_edge_are_told_once_until_all_fit() {
    let dir = crate::harness::scratch().join("desktop-full");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Desktop")).unwrap();
    crate::state::OWN_PATH.set(Some(dir.join("state.toml")));
    let file = |i: usize| dir.join("Desktop").join(format!("{i:02}.txt"));
    for i in 0..60 {
        std::fs::write(file(i), "").unwrap();
    }
    let mut h = crate::harness::Harness::new();
    let only = h.output("TEST-1", 400, 300);
    create(
        &mut h.state,
        dir.join("Desktop"),
        crate::state::load(),
        None,
    );
    h.state.toggle_auto_arrange();
    assert!(h.state.desktop_auto_arrange());
    h.state.rescan_desktop();
    h.run_for(10);
    let told = |h: &crate::harness::Harness| {
        crate::notifyview::last_own_text(&h.state).filter(|(title, _)| title == "Desktop full")
    };
    let view = h.state.desktop.as_ref().unwrap();
    let (grid, area) = (h.state.desktop_grid(), h.state.desktop_area());
    let past = (view.cells.iter())
        .filter(|r| !desktop::in_grid(grid, area, **r))
        .count();
    assert!(past > 1, "{past} of 60 icons lie past the edge");
    let (_, body) = told(&h).expect("the notice shows");
    assert_eq!(
        body,
        format!("{past} icons do not fit on the desktop. Its folder shows them all.")
    );
    let first = crate::notifyview::last_own(&h.state);
    crate::notifyview::notice(&mut h.state, crate::notifyview::Own::Config, "other", "");
    h.state.rescan_desktop();
    h.run_for(10);
    assert_eq!(told(&h), None, "told once");
    h.state.scene.remove_output(&only);
    h.state.output_removed(&only);
    h.run_for(10);
    h.output("TEST-1", 400, 300);
    h.run_for(10);
    assert_eq!(told(&h), None, "the only monitor unplugged and back");
    assert!(h.state.notify.log.get(first).is_some());
    for i in 1..60 {
        std::fs::remove_file(file(i)).unwrap();
    }
    h.state.rescan_desktop();
    h.run_for(10);
    assert!(
        h.state.notify.log.get(first).is_none(),
        "the notice goes once all fit"
    );
    for i in 1..60 {
        std::fs::write(file(i), "").unwrap();
    }
    h.state.rescan_desktop();
    h.run_for(10);
    assert!(told(&h).is_some(), "it filled up again");
    assert_eq!(crate::notifyview::last_own(&h.state), first);
    crate::state::OWN_PATH.set(None);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// It goes ahead of an older icon saved in another 100% cell that converts into the same one.
#[test]
fn an_answer_before_the_first_read_keeps_its_cell_through_the_conversion() {
    let desk = crate::harness::scratch().join("desktop-early-answer");
    let _ = std::fs::remove_dir_all(&desk);
    std::fs::create_dir_all(&desk).unwrap();
    std::fs::write(desk.join("x.txt"), "").unwrap();
    std::fs::write(desk.join("old.txt"), "").unwrap();
    let config = crate::config::Config::parse("[accessibility]\ntext_size = 200\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let grid = h.state.desktop_grid();
    let asked = desktop::to_saved(grid, (3, 2));
    let sibling = (0..20)
        .flat_map(|c| (0..20).map(move |r| (c, r)))
        .find(|&c| c != asked && desktop::from_saved(grid, c) == (3, 2))
        .expect("a second 100% cell in the grown one");
    let persisted = crate::state::Persisted {
        desktop_positions: [("old.txt".to_string(), sibling)].into(),
        ..Default::default()
    };
    create(&mut h.state, desk.clone(), persisted, None);
    assert!(h.state.desktop.as_ref().unwrap().unconverted);
    h.state.land_icon("x.txt", (3, 2).into());
    h.state.rescan_desktop();
    let view = h.state.desktop.as_ref().unwrap();
    assert_eq!(view.positions["x.txt"], (3, 2));
    let at = |n: &str| {
        let r = view.cells[icon(&h, n)];
        desktop::cell_at(grid, h.state.desktop_area(), r.x, r.y)
    };
    assert_eq!(at("x.txt"), (3, 2));
    assert_ne!(at("old.txt"), (3, 2), "the older icon gives the cell up");
    std::fs::remove_dir_all(&desk).unwrap();
}

#[test]
fn a_launchers_name_key_moves_to_its_file_name_once() {
    let launcher = |file: &str, name: &str| DesktopEntry {
        name: file.into(),
        label: name.into(),
        icon: "firefox".into(),
        target: Target::Launch(
            apps::parse_desktop(
                &format!("[Desktop Entry]\nType=Application\nName={name}\nExec=x\n"),
                &file.parse().unwrap(),
            )
            .unwrap()
            .into(),
        ),
        path: PathBuf::from(file),
        shortcut: true,
        broken: false,
        kind: desktop::Kind::File,
        is_dir: false,
        allow_launching: false,
        picture: None,
        zip: None,
        facts: Default::default(),
    };
    let plain = |name: &str| DesktopEntry {
        name: name.into(),
        label: name.into(),
        icon: "text-x-generic".into(),
        target: Target::Open(PathBuf::from(name)),
        path: PathBuf::from(name),
        shortcut: false,
        broken: false,
        kind: desktop::Kind::File,
        is_dir: false,
        allow_launching: false,
        picture: None,
        zip: None,
        facts: Default::default(),
    };
    let entries = [
        launcher("firefox.desktop", "Firefox"),
        launcher("firefox (2).desktop", "Firefox"),
        launcher("notes.desktop", "notes.txt"),
        plain("notes.txt"),
    ];
    let mut positions = BTreeMap::from([
        ("Firefox".to_string(), (3, 1)),
        ("notes.txt".to_string(), (0, 5)),
    ]);
    assert!(migrate_launcher_keys(&entries, &mut positions));
    assert_eq!(
        positions,
        BTreeMap::from([
            ("firefox.desktop".to_string(), (3, 1)),
            ("notes.txt".to_string(), (0, 5)),
        ]),
        "the first Firefox takes the cell; notes.txt keeps its own"
    );
    assert!(!migrate_launcher_keys(&entries, &mut positions));
}

#[test]
fn recycle_bin_menu_greys_empty_and_entry_cannot_be_trashed() {
    use DesktopCommand::*;
    let (items, commands) = bin_menu(true);
    assert_eq!(
        commands,
        vec![
            Some(Open),
            Some(Explore),
            None,
            None,
            Some(CreateShortcut),
            None,
            Some(BinProperties)
        ]
    );
    assert!(
        matches!(&items[2], MenuItem::Entry { enabled: false, label, .. } if label == "Empty Recycle Bin")
    );
    assert!(matches!(items[0], MenuItem::Entry { bold: true, .. }));
    let (_, commands) = bin_menu(false);
    assert_eq!(commands[2], Some(EmptyBin));
    let (items, commands) = place_menu(desktop::Place::Documents, true, None);
    let folder_rows = vec![
        Some(Open),
        Some(Explore),
        Some(OpenTerminal),
        None,
        Some(Copy),
        None,
        Some(CreateShortcut),
        Some(Trash),
        Some(Rename),
        None,
        Some(IconProperties),
    ];
    assert_eq!(commands, folder_rows);
    assert_eq!(
        place_menu(desktop::Place::Home, true, None),
        (items, commands)
    );
    let (items, commands) = place_menu(desktop::Place::Computer, false, None);
    assert_eq!(
        commands,
        vec![
            Some(Open),
            None,
            Some(CreateShortcut),
            Some(Trash),
            Some(Rename),
            None,
            Some(RepriseSettings),
            Some(AboutReprise),
        ]
    );
    let rows: Vec<(String, Option<usize>, bool)> = items
        .iter()
        .filter_map(|i| match i {
            MenuItem::Entry {
                label,
                mnemonic,
                bold,
                ..
            } => Some((label.clone(), *mnemonic, *bold)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Open".to_string(), Some(0), true),
            ("Create Shortcut".to_string(), Some(7), false),
            ("Delete".to_string(), Some(0), false),
            ("Rename".to_string(), Some(4), false),
            ("Reprise Settings".to_string(), Some(10), false),
            ("About Reprise".to_string(), Some(0), false),
        ]
    );
    let keys: std::collections::HashSet<char> = rows
        .iter()
        .map(|(l, m, _)| l.chars().nth(m.unwrap()).unwrap().to_ascii_lowercase())
        .collect();
    assert_eq!(keys.len(), rows.len(), "no two rows share an access key");
    let pc = desktop::place("computer").unwrap();
    assert_eq!(
        (pc.name.as_str(), pc.icon.as_str()),
        ("Computer", "computer")
    );
    assert!(matches!(&pc.target, Target::Uri(u) if u == "computer:///"));
    assert_eq!(pc.kind, desktop::Kind::Place(desktop::Place::Computer));
    assert!(desktop::place("my-music").is_none());
    let cmd = desktop::place_command(&pc);
    assert_eq!(cmd.as_deref(), Some("reprise-explorer Computer"));
    let bin = desktop::recycle_bin(PathBuf::from("/t/files"), false);
    assert_eq!(
        desktop::place_command(&bin).as_deref(),
        Some("reprise-explorer \"Recycle Bin\"")
    );
    assert_eq!(
        (bin.name.as_str(), bin.icon.as_str()),
        ("Recycle Bin", "user-trash-full")
    );
    assert_eq!(
        desktop::recycle_bin(PathBuf::from("/t/files"), true).icon,
        "user-trash"
    );
    assert_eq!(bin.kind, desktop::Kind::RecycleBin);
}

#[test]
fn a_slideshow_adds_next_desktop_background_after_refresh() {
    let (items, commands) = desktop_menu(Pastable::Nothing, true, None, true);
    assert_eq!(items.len(), 16);
    assert_eq!(commands[2], Some(DesktopCommand::Refresh));
    assert_eq!(commands[3], Some(DesktopCommand::NextBackground));
    assert_eq!(commands[4], Some(DesktopCommand::OpenTerminal));
    assert!(matches!(
        &items[3],
        MenuItem::Entry { label, mnemonic: Some(13), enabled: true, .. }
            if label == "Next Desktop Background"
    ));
    assert!(matches!(items[5], MenuItem::Separator));
    assert_eq!(
        desktop_menu(Pastable::Nothing, true, None, false).0.len(),
        15
    );
}

#[test]
fn with_the_files_off_the_desktop_menu_greys_new_and_paste() {
    let (items, commands) = desktop_menu(Pastable::Files, false, None, false);
    for i in [5, 6, 7, 9] {
        assert!(
            matches!(items[i], MenuItem::Entry { enabled: false, .. }),
            "row {i} is greyed with the desktop's files off"
        );
        assert_eq!(commands[i], None, "row {i} does nothing");
    }
    // New keeps its submenu arrow, greyed.
    assert!(matches!(items[9], MenuItem::Entry { submenu: true, .. }));
    for i in [0, 1, 2, 3, 11, 12, 14] {
        assert!(matches!(items[i], MenuItem::Entry { enabled: true, .. }));
    }
    assert_eq!(commands[2], Some(DesktopCommand::Refresh));
    assert_eq!(commands[3], Some(DesktopCommand::OpenTerminal));
    assert_eq!(commands[11], Some(DesktopCommand::RepriseSettings));
    assert_eq!(commands[12], Some(DesktopCommand::AboutReprise));
    assert_eq!(commands[14], Some(DesktopCommand::DesktopProperties));
}

#[test]
fn the_desktop_menu_s_undo_row_names_each_kind_of_action() {
    let entry = "1:1".parse().unwrap();
    let names: [&str; reprisefs::undo::Label::ALL.len()] = [
        "Move",
        "Rename",
        "Delete",
        "Copy",
        "Extract",
        "New",
        "Restore",
        "Rotate",
        "Permissions",
        "Create Shortcut",
        "Sort",
    ];
    for (kind, name) in reprisefs::undo::Label::ALL.into_iter().zip(names) {
        let (items, _) = desktop_menu(Pastable::Nothing, true, Some((entry, kind, true)), false);
        let MenuItem::Entry { label, .. } = &items[7] else {
            panic!("the Undo row is an entry");
        };
        assert_eq!(*label, format!("Undo {name}"));
    }
}

#[test]
fn the_desktop_and_computer_menus_give_each_live_row_its_own_access_key() {
    let entry = "1:1".parse().unwrap();
    let menus = [
        desktop_menu(
            Pastable::Files,
            true,
            Some((entry, reprisefs::undo::Label::New, true)),
            true,
        )
        .0,
        place_menu(desktop::Place::Computer, true, None).0,
    ];
    for items in menus {
        let mut keys: Vec<char> = items.iter().filter_map(MenuItem::access_key).collect();
        let all = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), all, "a shared access key among {items:?}");
    }
}

#[test]
fn desktop_menu_lists_its_commands_with_separators() {
    let (items, commands) = desktop_menu(Pastable::Nothing, true, None, false);
    assert_eq!(items.len(), 15);
    assert_eq!(commands[0], Some(DesktopCommand::ArrangeIcons));
    assert!(matches!(items[0], MenuItem::Entry { submenu: true, .. }));
    assert_eq!(commands[1], Some(DesktopCommand::Widgets));
    assert!(matches!(
        &items[1],
        MenuItem::Entry { label, mnemonic: Some(2), submenu: true, .. } if label == "Widgets"
    ));
    assert_eq!(commands[2], Some(DesktopCommand::Refresh));
    assert_eq!(commands[3], Some(DesktopCommand::OpenTerminal));
    assert!(matches!(
        &items[3],
        MenuItem::Entry { label, mnemonic: Some(15), .. } if label == "Open in Terminal"
    ));
    assert!(matches!(items[4], MenuItem::Separator));
    // Paste and Paste Shortcut are there, greyed out with nothing
    // copied.
    assert!(matches!(items[5], MenuItem::Entry { enabled: false, .. }));
    assert!(matches!(items[6], MenuItem::Entry { enabled: false, .. }));
    assert_eq!(commands[5], None);
    assert!(matches!(items[8], MenuItem::Separator));
    assert_eq!(commands[9], Some(DesktopCommand::New));
    assert!(matches!(items[9], MenuItem::Entry { submenu: true, .. }));
    assert!(matches!(items[10], MenuItem::Separator));
    assert_eq!(commands[11], Some(DesktopCommand::RepriseSettings));
    assert!(matches!(
        &items[11],
        MenuItem::Entry { label, mnemonic: Some(10), .. } if label == "Reprise Settings"
    ));
    assert_eq!(commands[12], Some(DesktopCommand::AboutReprise));
    assert!(matches!(
        &items[12],
        MenuItem::Entry { label, mnemonic: Some(0), .. } if label == "About Reprise"
    ));
    assert!(matches!(items[13], MenuItem::Separator));
    assert_eq!(commands[14], Some(DesktopCommand::DesktopProperties));
    assert!(matches!(
        &items[14],
        MenuItem::Entry { label, mnemonic: Some(1), .. } if label == "Properties"
    ));
    let (items, commands) = new_menu(&[]);
    assert_eq!(items.len(), 5);
    assert_eq!(commands[0], Some(DesktopCommand::NewFolder));
    assert_eq!(commands[1], Some(DesktopCommand::NewShortcut));
    assert!(matches!(items[2], MenuItem::Separator));
    assert_eq!(commands[3], Some(DesktopCommand::NewTextDocument));
    assert_eq!(commands[4], Some(DesktopCommand::NewCompressedFolder));
    assert!(matches!(
        &items[4],
        MenuItem::Entry { label, mnemonic: Some(12), .. } if label == "Compressed (zipped) Folder"
    ));
    let (items, commands) = arrange_menu(true, desktop::ArrangeBy::Type);
    let by = |b| Some(DesktopCommand::ArrangeBy(b));
    use desktop::ArrangeBy::{Modified, Name, Size, Type};
    assert_eq!(
        commands,
        vec![
            by(Name),
            by(Size),
            by(Type),
            by(Modified),
            None,
            Some(DesktopCommand::AutoArrange),
            None
        ]
    );
    let radios: Vec<bool> = (items[..4].iter())
        .map(|i| {
            matches!(
                i,
                MenuItem::Entry {
                    radio: true,
                    checked: true,
                    ..
                }
            )
        })
        .collect();
    assert_eq!(radios, [false, false, true, false], "the sort in force");
    assert!(matches!(items[5], MenuItem::Entry { checked: true, .. }));
    assert!(matches!(
        &items[6],
        MenuItem::Entry { label, checked: true, enabled: false, .. } if label == "Align to Grid"
    ));
    assert!(matches!(
        arrange_menu(false, Name).0[5],
        MenuItem::Entry { checked: false, .. }
    ));
    let mut keys: Vec<char> = (items.iter())
        .filter_map(|i| match i {
            MenuItem::Entry {
                label,
                mnemonic: Some(at),
                ..
            } => label.chars().nth(*at)?.to_lowercase().next(),
            _ => None,
        })
        .collect();
    assert_eq!(keys.len(), 6);
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), 6, "each row its own access key");
    let (items, commands) = desktop_menu(Pastable::Files, true, None, false);
    assert!(matches!(items[5], MenuItem::Entry { enabled: true, .. }));
    assert_eq!(commands[5], Some(DesktopCommand::Paste));
    assert_eq!(commands[6], Some(DesktopCommand::PasteShortcut));
    let (items, _) = desktop_menu(Pastable::Nothing, true, None, false);
    for i in [0, 1, 2, 3, 5, 6, 7, 9, 11, 12, 14] {
        assert!(matches!(
            items[i],
            MenuItem::Entry {
                mnemonic: Some(_),
                ..
            }
        ));
    }
}

#[test]
fn icon_menu_has_its_rows_with_open_bold() {
    use DesktopCommand::*;
    let (items, commands) = icon_menu(IconMenu::default());
    assert_eq!(
        commands,
        vec![
            Some(Open),
            Some(OpenWith),
            None,
            Some(SendTo),
            None,
            Some(Cut),
            Some(Copy),
            Some(CopyAsPath),
            None,
            Some(CreateShortcut),
            Some(Trash),
            Some(Rename),
            None,
            Some(IconProperties)
        ]
    );
    assert!(matches!(items[0], MenuItem::Entry { bold: true, .. }));
    assert!(matches!(items[2], MenuItem::Separator));
    assert!(matches!(items[3], MenuItem::Entry { submenu: true, .. }));
    assert!(matches!(items[8], MenuItem::Separator));
    let (items, commands) = icon_menu(IconMenu {
        is_dir: true,
        print: true,
        edit: true,
        ..Default::default()
    });
    assert_eq!(commands[1], Some(Explore));
    assert!(matches!(&items[1], MenuItem::Entry { label, .. } if label == "Explore"));
    assert_eq!(commands[2], Some(OpenTerminal));
    assert!(matches!(&items[2], MenuItem::Entry { label, .. } if label == "Open in Terminal"));
    assert_eq!(commands[3], Some(DiskUsage));
    assert!(matches!(&items[4], MenuItem::Separator));
    assert!(matches!(
        &items[5],
        MenuItem::Entry { label, enabled: false, .. } if label == "Sharing and Security..."
    ));
    assert_eq!(commands[5], None);
    assert_eq!(commands[7], Some(SendTo));
    assert_eq!(commands[9], Some(Cut));
    let (items, commands) = icon_menu(IconMenu::default());
    assert_eq!(commands[1], Some(OpenWith));
    assert!(matches!(&items[1], MenuItem::Entry { submenu: true, .. }));
    let (_, commands) = icon_menu(IconMenu {
        print: true,
        edit: true,
        ..Default::default()
    });
    assert_eq!(
        &commands[..4],
        &[Some(Open), Some(Print), Some(Edit), Some(OpenWith)]
    );
    let (_, commands) = icon_menu(IconMenu {
        edit: true,
        ..Default::default()
    });
    assert_eq!(&commands[..3], &[Some(Open), Some(Edit), Some(OpenWith)]);
    let (items, commands) = icon_menu(IconMenu {
        extract: Some("R&D/".into()),
        ..Default::default()
    });
    use reprisefs::extract::ExtractAt as At;
    assert_eq!(
        &commands[1..5],
        &[
            Some(OpenWith),
            Some(Extract(At::All)),
            Some(Extract(At::Here)),
            Some(Extract(At::Folder)),
        ]
    );
    let labels: Vec<&str> = (items[2..5].iter())
        .filter_map(|i| match i {
            MenuItem::Entry { label, .. } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        labels,
        ["Extract All...", "Extract Here", "Extract to R&D/"]
    );
    let (items, commands) = icon_menu(IconMenu {
        rotate: true,
        ..Default::default()
    });
    for (label, cw) in [
        ("Rotate Clockwise", true),
        ("Rotate Counterclockwise", false),
    ] {
        let at = (commands.iter().position(|c| *c == Some(Rotate(cw)))).expect("a Rotate row");
        assert!(matches!(&items[at], MenuItem::Entry { label: l, .. } if l == label));
    }
    let (items, commands) = icon_menu(IconMenu {
        edit: true,
        allow_launching: true,
        ..Default::default()
    });
    assert_eq!(commands[3], Some(AllowLaunching));
    assert!(matches!(
        &items[3],
        MenuItem::Entry { label, mnemonic: Some(6), .. } if label == "Allow Launching"
    ));
    let (items, commands) = open_with_menu(&[
        ("vim.desktop".parse().unwrap(), "Vim".into()),
        ("tj.desktop".parse().unwrap(), "Tom & Jerry".into()),
    ]);
    assert_eq!(
        commands,
        vec![
            Some(OpenWithApp("vim.desktop".parse().unwrap())),
            Some(OpenWithApp("tj.desktop".parse().unwrap())),
            None,
            Some(ChooseProgram)
        ]
    );
    assert!(
        matches!(&items[1], MenuItem::Entry { label, mnemonic: None, .. } if label == "Tom & Jerry")
    );
    assert!(matches!(items[2], MenuItem::Separator));
    let (items, commands) = open_with_menu(&[]);
    assert_eq!(commands, vec![Some(ChooseProgram)]);
    assert!(matches!(&items[0], MenuItem::Entry { label, .. } if label == "Choose Program..."));
}

#[test]
fn paste_on_an_icon_greys_when_the_clipboard_holds_nothing_it_takes() {
    let paste = |m: IconMenu| {
        let (items, commands) = icon_menu(m);
        let at = commands
            .iter()
            .position(|c| {
                matches!(
                    c,
                    Some(DesktopCommand::PasteInto | DesktopCommand::PasteOpen)
                )
            })
            .expect("a Paste row");
        matches!(&items[at], MenuItem::Entry { label, enabled, .. } if label == "Paste" && *enabled)
    };
    let folder = |paste| IconMenu {
        is_dir: true,
        paste,
        ..Default::default()
    };
    let zip = |paste| IconMenu {
        zip: Some(true),
        paste,
        ..Default::default()
    };
    let launcher = |paste| IconMenu {
        launcher: true,
        takes_files: true,
        paste,
        ..Default::default()
    };
    let no_files = IconMenu {
        takes_files: false,
        ..launcher(Pastable::Files)
    };
    for (what, m, live) in [
        ("folder", folder(Pastable::Nothing), false),
        ("folder", folder(Pastable::Picture), true),
        ("folder", folder(Pastable::Files), true),
        ("zip", zip(Pastable::Nothing), false),
        ("zip", zip(Pastable::Picture), false),
        ("zip", zip(Pastable::Files), true),
        ("launcher", launcher(Pastable::Nothing), false),
        ("launcher", launcher(Pastable::Picture), false),
        ("launcher", launcher(Pastable::Files), true),
        ("file-less launcher", no_files, false),
    ] {
        let clip = format!("{:?}", m.paste);
        assert_eq!(
            paste(m),
            live,
            "a {what}'s Paste with {clip} on the clipboard"
        );
    }
}

#[test]
fn a_folder_offers_paste_and_a_launcher_a_greyed_run_as() {
    use DesktopCommand::*;
    let label = |items: &[MenuItem], i: usize| match &items[i] {
        MenuItem::Entry { label, enabled, .. } => (label.clone(), *enabled),
        _ => (String::new(), false),
    };
    for in_set in [false, true] {
        let (items, commands) = icon_menu(IconMenu {
            is_dir: true,
            in_set,
            paste: Pastable::Files,
            ..Default::default()
        });
        let copy = commands.iter().position(|c| *c == Some(Copy)).unwrap();
        assert_eq!(label(&items, copy + 1), ("Paste".into(), true));
        assert_eq!(commands[copy + 1], Some(PasteInto));
        assert!(matches!(
            &items[copy + 1],
            MenuItem::Entry {
                mnemonic: Some(0),
                ..
            }
        ));
        assert_eq!(commands[copy + 2], Some(CopyAsPath));
        assert!(matches!(items[copy + 3], MenuItem::Separator));
    }
    let (_, commands) = icon_menu(IconMenu::default());
    assert!(!commands.contains(&Some(PasteInto)));
    for open in [ScriptOpen::Run, ScriptOpen::Terminal] {
        let (items, commands) = icon_menu(IconMenu {
            script: Some(open),
            ..Default::default()
        });
        assert_eq!(label(&items, 0), ("Run".into(), true));
        assert_eq!(label(&items, 1), ("Run in Terminal".into(), true));
        assert_eq!(
            &commands[..3],
            &[
                Some(Run(ScriptOpen::Run)),
                Some(Run(ScriptOpen::Terminal)),
                Some(OpenWith)
            ]
        );
        let bold = |i: usize| matches!(&items[i], MenuItem::Entry { bold: true, .. });
        assert_eq!(
            (bold(0), bold(1)),
            (open == ScriptOpen::Run, open == ScriptOpen::Terminal)
        );
    }
    let (items, commands) = icon_menu(IconMenu {
        launcher: true,
        ..Default::default()
    });
    assert_eq!(label(&items, 1), ("Run as...".into(), false));
    assert!(matches!(
        &items[1],
        MenuItem::Entry {
            mnemonic: Some(4),
            ..
        }
    ));
    assert_eq!(&commands[..3], &[Some(Open), None, Some(EditText)]);
    let (items, _) = icon_menu(IconMenu::default());
    assert!(
        items
            .iter()
            .all(|i| !matches!(i, MenuItem::Entry { label, .. } if label == "Run as..."))
    );
}

#[test]
fn a_launcher_has_paste_under_copy_and_no_open_with() {
    use DesktopCommand::*;
    let (items, commands) = icon_menu(IconMenu {
        launcher: true,
        takes_files: true,
        edit: true,
        paste: Pastable::Files,
        ..Default::default()
    });
    assert_eq!(
        commands,
        vec![
            Some(Open),
            None,
            Some(Edit),
            Some(EditText),
            None,
            Some(SendTo),
            None,
            Some(Cut),
            Some(Copy),
            Some(PasteOpen),
            Some(CopyAsPath),
            None,
            Some(CreateShortcut),
            Some(Trash),
            Some(Rename),
            None,
            Some(IconProperties)
        ]
    );
    assert!(matches!(
        &items[9],
        MenuItem::Entry { label, enabled: true, mnemonic: Some(0), .. } if label == "Paste"
    ));
}

#[test]
fn an_icon_in_a_set_keeps_its_own_menu_less_sharing() {
    use DesktopCommand::*;
    let (items, commands) = icon_menu(IconMenu {
        is_dir: true,
        in_set: true,
        ..Default::default()
    });
    assert_eq!(
        commands,
        vec![
            Some(Open),
            Some(Explore),
            Some(OpenTerminal),
            Some(DiskUsage),
            None,
            Some(SendTo),
            None,
            Some(Cut),
            Some(Copy),
            Some(PasteInto),
            Some(CopyAsPath),
            None,
            Some(CreateShortcut),
            Some(Trash),
            Some(Rename),
            None,
            Some(IconProperties)
        ]
    );
    assert!(
        items
            .iter()
            .all(|i| !matches!(i, MenuItem::Entry { label, .. } if label.starts_with("Sharing")))
    );
    let set = icon_menu(IconMenu {
        print: true,
        allow_launching: true,
        in_set: true,
        ..Default::default()
    })
    .1;
    assert_eq!(
        set,
        icon_menu(IconMenu {
            print: true,
            allow_launching: true,
            ..Default::default()
        })
        .1
    );
    assert_eq!(
        &set[..4],
        &[
            Some(Open),
            Some(Print),
            Some(OpenWith),
            Some(AllowLaunching)
        ]
    );
}

#[test]
fn a_band_edge_cropped_from_its_strip_matches_one_drawn_in_place() {
    use reprisekit::classic::widgets::draw_focus_ring_screen;
    let ink = reprisekit::theme::Color::rgb(255, 255, 255);
    for scale in [1, 2] {
        for (edge, vertical) in [
            (Rect::new(10, 20, 7, 1), false),
            (Rect::new(11, 20, 7, 1), false),
            (Rect::new(-3, 4, 1, 9), true),
            (Rect::new(5, 8, 1, 6), true),
        ] {
            let mut direct = crate::raster::Canvas::new(
                (edge.width * scale) as u32,
                (edge.height * scale) as u32,
            );
            let full = Rect::new(0, 0, edge.width * scale, edge.height * scale);
            draw_focus_ring_screen(&mut direct, full, scale, ink, (edge.x, edge.y));
            let strip = band_strip(20, vertical, scale, ink);
            let crop = band_crop(edge, vertical, scale);
            assert_eq!((crop.width, crop.height), (full.width, full.height));
            for y in 0..full.height {
                for x in 0..full.width {
                    assert_eq!(
                        strip.get(crop.x + x, crop.y + y),
                        direct.get(x, y),
                        "edge {edge:?} at scale {scale}: px ({x}, {y}) matches the in-place ring"
                    );
                }
            }
        }
    }
}

#[test]
fn the_drop_menu_bolds_the_natural_row_and_greys_what_the_drag_disallows() {
    use crate::dragview::{Allowed, DropOp};
    let bold = |items: &[MenuItem]| -> Vec<bool> {
        items
            .iter()
            .map(|i| matches!(i, MenuItem::Entry { bold: true, .. }))
            .collect()
    };
    let (drop, drop_cmds) = drop_menu(false, DropOp::Move, Allowed::ALL);
    assert_eq!(drop_cmds[1], Some(DesktopCommand::DropMove));
    assert_eq!(bold(&drop), [false, true, false, false, false]);
    assert_eq!(drop_cmds[4], Some(DesktopCommand::DropCancel));
    let enabled = |allowed| -> Vec<bool> {
        drop_menu(false, DropOp::Copy, allowed)
            .0
            .iter()
            .map(|i| matches!(i, MenuItem::Entry { enabled: true, .. }))
            .collect()
    };
    let only = |copy, moves| Allowed { copy, moves };
    assert_eq!(enabled(only(true, false)), [true, false, true, false, true]);
    assert_eq!(
        enabled(only(false, true)),
        [false, true, false, false, true]
    );
    assert_eq!(
        bold(&drop_menu(false, DropOp::Copy, Allowed::ALL).0),
        [true, false, false, false, false]
    );
    assert_eq!(
        bold(&drop_menu(false, DropOp::Shortcut, Allowed::ALL).0),
        [false, false, true, false, false]
    );
    let (drop, drop_cmds) = drop_menu(true, DropOp::Copy, Allowed::ALL);
    assert_eq!(
        drop_cmds,
        [
            Some(DesktopCommand::DropMove),
            Some(DesktopCommand::DropShortcut),
            None,
            Some(DesktopCommand::DropCancel),
        ]
    );
    assert!(matches!(drop[0], MenuItem::Entry { bold: true, .. }));
}

#[test]
fn a_drag_carries_the_grabbed_icon_first_then_its_set() {
    let entries = [file("a.txt"), file("b.txt"), file("c.txt")];
    let sources: Vec<String> = aimed_in(&entries, &[0, 1, 2], 1, false)
        .into_iter()
        .map(|i| match source_of(&entries[i]) {
            crate::dragview::DragSource::Icon { name, .. } => name,
            other => panic!("an icon drags as an icon, not {other:?}"),
        })
        .collect();
    assert_eq!(sources, ["b.txt", "a.txt", "c.txt"]);
}

#[test]
fn a_dragged_icon_picture_keeps_the_spot_the_press_grabbed() {
    use crate::input::BTN_LEFT;
    let (mut h, _desk) = desktop_in("desktop-drag-grab", &["f3.txt"]);
    let cell = h.state.desktop.as_ref().unwrap().cells[icon(&h, "f3.txt")];
    let press = (f64::from(cell.x + cell.width / 2), f64::from(cell.y + 20));
    h.pointer_to(press.0, press.1);
    h.button(BTN_LEFT, true);
    h.pointer_to(press.0 + 120.0, press.1 + 50.0);
    h.pointer_to(press.0 + 121.0, press.1 + 50.0);
    let image = h.state.drags.armed.as_ref().and_then(|d| d.image);
    let at = image.and_then(|i| h.state.scene.position(i));
    assert_eq!(
        at.map(|p| (p.x, p.y)),
        Some((cell.x + 121, cell.y + 50)),
        "the picture moves with the pointer from where the icon lay"
    );
    h.button(BTN_LEFT, false);
}

#[test]
fn a_band_below_an_icons_label_leaves_it_and_selects_the_icons_it_crosses() {
    let (mut h, _) = desktop_in("desktop-band", &["diary.txt", "fresh.txt", "later.txt"]);
    let (first, second) = (icon(&h, "diary.txt"), icon(&h, "fresh.txt"));
    let (cells, u, px) = (
        h.state.desktop.as_ref().unwrap().cells.clone(),
        h.state.config.theme.text,
        h.state.config.theme.fonts.size_px,
    );
    let label = h.state.desktop.as_ref().unwrap().entries[first]
        .label
        .clone();
    let [_, under] = desktop::hit_rects(
        h.state.text.for_output(1),
        &label,
        px,
        h.state.desktop_grid(),
        u,
        cells[first],
    );
    let top = under.bottom() + 1;
    assert!(
        top < cells[first].bottom(),
        "room below the label in its cell"
    );
    let x = cells[second].x + 40;
    let mid = |r: Rect| (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
    let on_label = mid(under);
    assert_eq!(h.state.desktop_hit(on_label.0, on_label.1), Some(first));
    let hit = h.state.desktop_hit(f64::from(x), f64::from(top));
    assert_eq!(hit, None, "under the label is bare desktop to a press too");
    h.state
        .desktop_press(hit, (x, top), 0, reprisekit::selection::Mods::default());
    let to = cells[second].bottom() + 2;
    h.state.drag_marquee(f64::from(x - 10), f64::from(to));
    let set = &h.state.desktop.as_ref().unwrap().selection.set;
    assert!(
        !set.contains(&first),
        "the band misses diary's icon and label"
    );
    assert!(set.contains(&second), "it crosses fresh");
    h.state.end_marquee();
}

#[test]
fn keys_on_a_selection_whose_focused_icon_was_ctrl_clicked_off_act_on_the_selection() {
    use crate::keyroute::{KeyPress, KeyRoute};
    use reprisekit::selection::Mods;
    let (mut h, _) = desktop_in("desktop-ctrl-off", &["a.txt", "b.txt"]);
    let (a, b) = (icon(&h, "a.txt"), icon(&h, "b.txt"));
    let centre = |h: &crate::harness::Harness, i: usize| {
        let c = h.state.desktop.as_ref().unwrap().cells[i];
        (c.x + c.width / 2, c.y + c.height / 4)
    };
    let ctrl = Mods {
        ctrl: true,
        shift: false,
    };
    let at = centre(&h, a);
    h.state.desktop_press(Some(a), at, 0, Mods::default());
    let at = centre(&h, b);
    h.state.desktop_press(Some(b), at, 5000, ctrl);
    h.state.desktop_press(Some(b), at, 10000, ctrl);
    let sel = &h.state.desktop.as_ref().unwrap().selection;
    assert_eq!(sel.focus, Some(b), "the keyboard is on b");
    assert_eq!(sel.set, [a].into(), "only a is selected");
    let press = KeyPress {
        syms: vec![crate::keys::KEY_Delete],
        lower: vec![crate::keys::KEY_Delete],
        mods: 0,
        pressed: true,
        place: None,
        latin: None,
    };
    let globals = h.state.global_binds();
    let modes = h.state.key_modes();
    let route = crate::keyroute::route(&modes, &press, &h.state.config.keybinds, &globals);
    assert_eq!(route.route, KeyRoute::IconTrash(a), "Delete takes a, not b");
    assert_eq!(h.state.selection_around(a), [a], "and only a");
}

#[test]
fn a_band_over_an_icon_and_back_off_leaves_no_icon_for_the_keys() {
    use crate::keyroute::{KeyPress, KeyRoute};
    let (mut h, _) = desktop_in("desktop-band-back", &["notes.txt"]);
    let notes = icon(&h, "notes.txt");
    let cell = h.state.desktop.as_ref().unwrap().cells[notes];
    let bare = (cell.right() + 200, cell.y + cell.height * 3 / 4);
    assert_eq!(
        h.state.desktop_hit(f64::from(bare.0), f64::from(bare.1)),
        None
    );
    let delete = |h: &crate::harness::Harness| {
        let press = KeyPress {
            syms: vec![crate::keys::KEY_Delete],
            lower: vec![crate::keys::KEY_Delete],
            mods: 0,
            pressed: true,
            place: None,
            latin: None,
        };
        let globals = h.state.global_binds();
        crate::keyroute::route(
            &h.state.key_modes(),
            &press,
            &h.state.config.keybinds,
            &globals,
        )
        .route
    };
    (h.state).desktop_press(None, bare, 0, reprisekit::selection::Mods::default());
    let picture = (cell.x + cell.width / 2, cell.y + cell.height / 4);
    h.state
        .drag_marquee(f64::from(picture.0), f64::from(picture.1));
    assert_eq!(
        delete(&h),
        KeyRoute::IconTrash(notes),
        "the band picked notes"
    );
    h.state
        .drag_marquee(f64::from(bare.0 + 20), f64::from(bare.1 + 6));
    h.state.end_marquee();
    let view = h.state.desktop.as_ref().unwrap();
    assert!(view.selection.set.is_empty(), "the band let go of notes");
    assert_eq!(h.state.key_modes().selected_icon, None, "no icon is chosen");
    assert!(
        !matches!(delete(&h), KeyRoute::IconTrash(_) | KeyRoute::IconErase(_)),
        "Delete sends nothing to the bin"
    );
}

#[test]
fn a_marquee_asks_for_frames_only_on_the_outputs_its_band_covers_or_covered() {
    for look in ["classic", "glass"] {
        let text = format!("[appearance]\ninterface = \"{look}\"\n");
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        create(
            &mut h.state,
            "/home/u/Desktop".into(),
            Default::default(),
            None,
        );
        h.state
            .desktop_press(None, (500, 400), 0, reprisekit::selection::Mods::default());
        let mut drag = |to: (f64, f64)| {
            crate::backend::take_asks();
            h.state.drag_marquee(to.0, to.1);
            let mut asked: Vec<String> = crate::backend::take_asks()
                .into_iter()
                .map(|(o, _)| o)
                .collect();
            asked.dedup();
            asked
        };
        assert_eq!(drag((600.0, 500.0)), ["TEST-1"], "{look}: a band on TEST-1");
        assert_eq!(
            drag((1100.0, 500.0)),
            ["TEST-1", "TEST-2"],
            "{look}: a band reaching TEST-2"
        );
        assert_eq!(
            drag((700.0, 450.0)),
            ["TEST-1", "TEST-2"],
            "{look}: TEST-2 loses the band"
        );
        assert_eq!(drag((650.0, 450.0)), ["TEST-1"], "{look}: back on TEST-1");
        crate::backend::take_asks();
        h.state.end_marquee();
        let asked = crate::backend::take_asks();
        assert!(!asked.is_empty(), "{look}: the band's end asks for a frame");
        assert!(
            asked.iter().all(|(o, _)| o == "TEST-1"),
            "{look}: only TEST-1: {asked:?}"
        );
    }
}

#[test]
fn open_in_terminal_starts_the_terminal_in_the_folder_icon_or_the_desktop() {
    use std::os::unix::fs::PermissionsExt;
    let home = std::env::temp_dir().join(format!("reprise-desk-terminal-{}", std::process::id()));
    let desk = home.join("Desktop");
    let folder = desk.join("Projects");
    std::fs::create_dir_all(&folder).unwrap();
    let term = home.join("term");
    std::fs::write(&term, "#!/bin/sh\n[ $# -eq 0 ] && touch opened-here\n").unwrap();
    std::fs::set_permissions(&term, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.config.terminal = term.display().to_string();
    create(&mut h.state, desk.clone(), Default::default(), None);
    let mut entry = file("Projects");
    entry.path = folder.clone();
    entry.target = Target::Open(folder.clone());
    entry.is_dir = true;
    h.state.desktop.as_mut().unwrap().entries.push(entry);
    let opened = |dir: &std::path::Path| {
        let marker = dir.join("opened-here");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !marker.exists() {
            assert!(
                std::time::Instant::now() < end,
                "the terminal opened in {dir:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    h.state.desktop_command(
        DesktopCommand::OpenTerminal,
        Some(desktop::IconId::File(folder.clone())),
    );
    opened(&folder);
    h.state.desktop_command(DesktopCommand::OpenTerminal, None);
    opened(&desk);
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn a_lone_folder_pins_or_unpins_from_its_menu() {
    use DesktopCommand::*;
    for (pinned, label, cmd) in [
        (false, "Pin to Places", Pin(true)),
        (true, "Unpin from Places", Pin(false)),
    ] {
        let (items, commands) = icon_menu(IconMenu {
            is_dir: true,
            pinned: Some(pinned),
            ..Default::default()
        });
        assert_eq!(commands[3], Some(cmd));
        assert!(matches!(&items[3], MenuItem::Entry { label: l, .. } if l == label));
    }
    let (_, commands) = icon_menu(IconMenu {
        is_dir: true,
        ..Default::default()
    });
    assert!(!commands.iter().any(|c| matches!(c, Some(Pin(_)))));
}

#[test]
fn documents_and_home_pin_and_unpin_from_their_menus() {
    use DesktopCommand::*;
    let dir = std::env::temp_dir().join(format!("reprise-desk-pins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let marks = dir.join("gtk-3.0/bookmarks");
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    create(&mut h.state, dir.join("Desktop"), Default::default(), None);
    let pins = reprisefs::pins::Pins::start_at(marks.clone(), || {});
    pins.wait_first(std::time::Duration::from_secs(5));
    h.state.dialogs.pins = Some(pins);
    let place = |place, dir: &str| desktop::DesktopEntry {
        is_dir: true,
        target: Target::Open(PathBuf::from(dir)),
        path: PathBuf::from(dir),
        kind: desktop::Kind::Place(place),
        ..file(dir)
    };
    let view = h.state.desktop.as_mut().unwrap();
    view.entries = vec![
        place(desktop::Place::Documents, "/home/u/Documents"),
        place(desktop::Place::Home, "/home/u"),
        desktop::place("computer").unwrap(),
        desktop::recycle_bin(PathBuf::from("/home/u/.local/share/Trash/files"), true),
    ];
    let pin_row = |state: &mut crate::compositor::State, i: usize| {
        let (items, commands) = state.icon_menu_rows(i).unwrap();
        let at = commands.iter().position(|c| matches!(c, Some(Pin(_))))?;
        let MenuItem::Entry { label, .. } = &items[at] else {
            panic!("the Pin row is an entry");
        };
        Some((label.clone(), commands[at].clone().unwrap()))
    };
    assert_eq!(pin_row(&mut h.state, 2), None, "Computer is not a folder");
    assert_eq!(
        pin_row(&mut h.state, 3),
        None,
        "the Recycle Bin is not a folder"
    );
    let wait_for = |state: &mut crate::compositor::State, i: usize, label: &str| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while pin_row(state, i).is_none_or(|(l, _)| l != label) {
            assert!(std::time::Instant::now() < end, "row {i} reads {label}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let bookmarks = || std::fs::read_to_string(&marks).unwrap_or_default();
    for (i, id, dir) in [
        (0, desktop::Place::Documents, "/home/u/Documents"),
        (1, desktop::Place::Home, "/home/u"),
    ] {
        let aim = || Some(desktop::IconId::System(desktop::Kind::Place(id)));
        assert_eq!(
            pin_row(&mut h.state, i),
            Some(("Pin to Places".to_string(), Pin(true)))
        );
        h.state.desktop_command(Pin(true), aim());
        crate::state::flush();
        assert_eq!(bookmarks(), format!("file://{dir}\n"));
        wait_for(&mut h.state, i, "Unpin from Places");
        assert_eq!(pin_row(&mut h.state, i).unwrap().1, Pin(false));
        h.state.desktop_command(Pin(false), aim());
        crate::state::flush();
        assert_eq!(bookmarks(), "", "{dir} unpinned");
        wait_for(&mut h.state, i, "Pin to Places");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn opening_a_disk_image_asks_before_mounting_it_and_starts_nothing() {
    use crate::dialog::Outcome;
    use reprisefs::program::Confirm;
    let mime = reprisefs::apps::mime_globs().mime_of_name("stick.img");
    if !mime.is_some_and(|m| reprisefs::udisks::is_disk_image(&m)) {
        eprintln!("SKIPPED: shared-mime-info gives .img no disk image type here");
        return;
    }
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("open-image");
    std::fs::create_dir_all(&dir).unwrap();
    let img = dir.join("stick.img");
    std::fs::write(&img, [0u8; 4096]).unwrap();
    h.state.open_document(&img, None, Confirm::Ask, true);
    assert_eq!(
        asked(&h),
        [Outcome::MountImage(img.clone()), Outcome::Close]
    );
    let d = &h.state.dialogs.views.last().unwrap().dialog;
    assert_eq!(d.title, reprisefs::udisks::mount_title());
    assert!(d.message_buttons()[1].2, "Enter cancels");
    assert_eq!(crate::spawn::recorded(), Vec::<String>::new());
}

#[test]
fn opening_a_file_no_program_takes_starts_explorers_open_with() {
    use reprisefs::program::Confirm;
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("open-unknown");
    std::fs::create_dir_all(&dir).unwrap();
    let data = dir.join("data.qqz");
    std::fs::write(&data, [0u8, 0xff, 7, 0x80]).unwrap();
    h.state.open_document(&data, None, Confirm::Ask, true);
    assert!(
        h.state.dialogs.views.is_empty(),
        "no dialog of the desktop's own"
    );
    assert_eq!(crate::spawn::recorded(), ["reprise-explorer"]);
}

/// The question `open_document` raised, as the actions of its buttons.
fn asked(h: &crate::harness::Harness) -> Vec<crate::dialog::Outcome> {
    let d = &h
        .state
        .dialogs
        .views
        .last()
        .expect("the run question")
        .dialog;
    d.answers().to_vec()
}

fn wine_index(types: &str) -> Vec<reprisefs::apps::AppEntry> {
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=W\nExec=wine start /unix %f\nMimeType={types};\n"
    );
    vec![reprisefs::apps::parse_desktop(&text, &"w.desktop".parse().unwrap()).unwrap()]
}

/// Allow and Run sets the owner's bit alone, only on the file the box showed.
#[test]
fn opening_a_program_without_its_execute_bit_asks_to_allow_it() {
    use crate::dialog::Outcome;
    use reprisefs::program::{Asked, Confirm, Question};
    use std::os::unix::fs::PermissionsExt;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("open-unmarked");
    std::fs::create_dir_all(&dir).unwrap();
    let tool = dir.join("tool");
    std::fs::write(&tool, std::fs::read("/usr/bin/true").unwrap()).unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o644)).unwrap();
    h.state.open_document(&tool, None, Confirm::Skip, true);
    let allow = Outcome::AllowRun {
        path: tool.clone(),
        open: h.state.config.script_open,
        shown: Question::new(&tool, Asked::Allow).shown(),
    };
    assert_eq!(asked(&h), [allow, Outcome::Close]);
    let form = h.state.dialogs.views.last().unwrap().dialog.form().unwrap();
    assert!(form.form.is_consent(), "the permission lasts");
    let mode = || std::fs::metadata(&tool).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(), 0o644, "nothing changes before the answer");
    h.state.close_dialog_at(h.state.dialogs.views.len() - 1);
    let shown = Question::new(&tool, Asked::Allow).shown();
    let swapped = dir.join("swapped");
    std::fs::copy(&tool, &swapped).unwrap();
    std::fs::rename(&swapped, &tool).unwrap();
    h.state.allow_and_run(tool.clone(), ScriptOpen::Run, shown);
    assert_eq!(mode(), 0o644, "another file took its name");
    assert!(last_box(&h).contains("changed"), "{}", last_box(&h));
    h.state.close_dialog_at(0);
    let shown = Question::new(&tool, Asked::Allow).shown();
    h.state.allow_and_run(tool.clone(), ScriptOpen::Run, shown);
    assert_eq!(mode(), 0o744);
    assert!(h.state.dialogs.views.is_empty(), "it starts with no box");
}

#[test]
fn opening_a_program_or_a_runnable_type_asks_and_records_only_on_run() {
    use crate::dialog::Outcome;
    use reprisefs::program::{Asked, Confirm, Program, Question};
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("open-document");
    std::fs::create_dir_all(&dir).unwrap();
    let elf = dir.join("invoice.pdf");
    std::fs::copy("/usr/bin/true", &elf).unwrap();
    h.state.open_recent_with(None, &elf);
    let how = Question::new(&elf, Asked::Binary).answered();
    assert_eq!(
        asked(&h),
        [
            Outcome::Script {
                path: elf.clone(),
                run: Some(ScriptOpen::Run),
                program: Program::Binary,
                how,
            },
            Outcome::Close
        ]
    );
    h.state.close_dialog_at(h.state.dialogs.views.len() - 1);
    std::fs::write(&elf, "#!/bin/sh\n").unwrap();
    h.state
        .run_program(&elf, Program::Binary, ScriptOpen::Run, how);
    assert!(last_box(&h).contains("changed"), "{}", last_box(&h));
    h.state.close_dialog_at(0);

    let exe = dir.join("setup.exe");
    std::fs::write(&exe, b"MZ").unwrap();
    let mime = reprisefs::apps::mime_globs().mime_of_name("setup.exe");
    if !mime.is_some_and(|m| reprisefs::program::runs_in_its_program(&m)) {
        eprintln!("SKIPPED: shared-mime-info gives .exe no runnable type here");
        return;
    }
    h.state.app_index = wine_index("application/x-msdownload;application/x-dosexec");
    h.state.open_document(&exe, None, Confirm::Ask, true);
    match &asked(&h)[..] {
        [Outcome::OpenRunnable { path, recent, .. }, Outcome::Close] => {
            assert_eq!(path, &exe);
            assert!(*recent, "Run, not the question, records the file");
        }
        other => panic!("{other:?}"),
    }
    h.state.close_dialog_at(0);
    let how = Question::new(&exe, Asked::Typed).answered();
    std::fs::write(&exe, b"MZ, another").unwrap();
    h.state.open_document(&exe, None, how, true);
    assert!(last_box(&h).contains("changed"), "{}", last_box(&h));
}

#[test]
fn opening_a_patch_a_registry_file_a_shortcut_or_an_hta_asks_and_enter_cancels() {
    use crate::dialog::Outcome;
    use reprisefs::program::Confirm;
    use reprisekit::controls::form::Key;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("open-wine-types");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, want) in [
        ("x.msp", reprisefs::program::PATCH_TYPE),
        ("x.reg", "text/x-ms-regedit"),
        ("x.url", "application/x-mswinurl"),
        ("x.hta", "application/hta"),
    ] {
        let mime = reprisefs::apps::mime_globs().mime_of_name(name);
        if mime.as_deref() != Some(want) {
            eprintln!("SKIPPED: shared-mime-info gives {name} {mime:?} here, not {want}");
            continue;
        }
        let file = dir.join(name);
        std::fs::write(&file, b"plain").unwrap();
        h.state.app_index = wine_index(want);
        h.state.open_document(&file, None, Confirm::Ask, true);
        match &asked(&h)[..] {
            [Outcome::OpenRunnable { path, .. }, Outcome::Close] => assert_eq!(path, &file),
            other => panic!("{name}: {other:?}"),
        }
        let last = h.state.dialogs.views.len() - 1;
        let d = &mut h.state.dialogs.views[last].dialog;
        assert_eq!(d.key(Key::Enter), Outcome::Close, "{name}: Enter cancels");
        h.state.close_dialog_at(last);
    }
}

/// Allow Launching marks and launches only the bytes the box showed: a file rewritten while the box
/// is up is asked about again, unmarked and with its mode kept.
#[test]
fn opening_a_launcher_not_allowed_yet_asks_and_allow_launching_launches_what_it_showed() {
    use crate::dialog::{Kind as FormKind, Outcome, Style};
    use reprisefs::program::Confirm;
    use reprisekit::controls::form::{Event, Key};
    use reprisekit::controls::msgbox;
    use std::os::unix::fs::PermissionsExt;
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("open-launcher");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("i22calc.desktop");
    let entry =
        |exec: &str| format!("[Desktop Entry]\nType=Application\nName=I22 Calc\nExec={exec}\n");
    std::fs::write(&path, entry("true")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let mode = || std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
    // The box up: its text, and what each of its buttons and Enter answer.
    let up = |h: &mut crate::harness::Harness| {
        let v = h.state.dialogs.views.last_mut().expect("the launcher box");
        assert_eq!(v.dialog.title, "Open File");
        let Style::Form(f) = &mut v.dialog.style else {
            panic!("the launcher box is a form");
        };
        assert!(matches!(&f.kind, FormKind::Launcher(p, _) if *p == path));
        let form = f.open_page_mut();
        assert!(form.is_consent(), "a consent box");
        let shown: String = (form.items.iter())
            .filter_map(|it| match &it.control {
                reprisekit::controls::form::Control::Lines(l) => Some(l.join(" ")),
                reprisekit::controls::form::Control::Button { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("|");
        let enter = form.key(Key::Enter);
        let press = |i| f.outcome(Event::Pressed(msgbox::button_id(i)));
        (shown, f.outcome(enter), press(0), press(1))
    };

    h.state.open_document(&path, None, Confirm::Ask, false);
    let (shown, enter, allow, as_text) = up(&mut h);
    assert!(
        shown.contains("Name: I22 Calc") && shown.contains("Command line: /"),
        "{shown}"
    );
    assert!(
        shown.ends_with("Allow &Launching|Open as &Text|Cancel"),
        "{shown}"
    );
    assert_eq!(enter, Outcome::Close, "Enter presses Cancel");
    assert!(
        crate::spawn::recorded().is_empty(),
        "nothing opens before the answer"
    );
    h.state.apply_dialog(as_text);
    assert_eq!(
        crate::spawn::recorded(),
        ["reprise-notepad"],
        "Open as Text"
    );

    h.state.open_document(&path, None, Confirm::Ask, false);
    let (.., allow_shown, _) = up(&mut h);
    assert_eq!(allow, allow_shown, "the same bytes, the same answer");
    std::fs::write(&path, entry("ruin")).unwrap();
    h.state.apply_dialog(allow_shown.clone());
    let (shown, .., allow_new, _) = up(&mut h);
    assert!(
        shown.contains("ruin"),
        "asked again about what it holds now: {shown}"
    );
    assert!(
        shown.starts_with("This file changed after Reprise showed it."),
        "the second box says the file changed: {shown}"
    );
    assert_ne!(allow_new, allow_shown);
    assert_eq!(
        crate::spawn::recorded(),
        ["reprise-notepad"],
        "nothing launched"
    );
    assert!(
        reprisefs::apps::read_trusted(&path).is_none(),
        "nothing marked"
    );
    assert_eq!(mode(), 0o644, "the mode is kept");

    std::fs::write(&path, entry("true")).unwrap();
    h.state.close_dialog_at(h.state.dialogs.views.len() - 1);
    h.state.apply_dialog(allow);
    let left = h.state.dialogs.views.last().map(|v| v.dialog.text.clone());
    if reprisefs::apps::read_trusted(&path).is_none() {
        eprintln!("SKIPPED: {} takes no user xattrs: {left:?}", dir.display());
        assert_eq!(mode(), 0o644, "no marker, no execute bit");
        return;
    }
    assert!(left.is_none(), "{left:?}");
    assert_eq!(mode(), 0o744, "the owner's execute bit");
    let recorded = crate::spawn::recorded();
    assert_eq!(recorded[0], "reprise-notepad");
    assert!(
        recorded.len() == 2 && recorded[1].starts_with('/') && recorded[1].ends_with("/true"),
        "the plan launched by its program's path: {recorded:?}"
    );
}

#[test]
fn allow_launching_from_the_menu_asks_with_the_launcher_box() {
    use crate::dialog::{Kind as FormKind, Style};
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("menu-launcher");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tool.desktop");
    let text = "[Desktop Entry]\nType=Application\nName=Tool\nExec=true\n";
    std::fs::write(&path, text).unwrap();
    let facts = crate::desktop::file_facts(&path);
    assert!(facts.allow_launching);
    let asked = |h: &mut crate::harness::Harness| {
        let v = h.state.dialogs.views.last().expect("the launcher box");
        let Style::Form(f) = &v.dialog.style else {
            panic!("the launcher box is a form");
        };
        assert!(
            matches!(&f.kind, FormKind::Launcher(p, ask) if *p == path && ask.allows()),
            "the box offering Allow Launching for {}",
            path.display()
        );
        assert!(
            reprisefs::apps::read_trusted(&path).is_none(),
            "nothing marked"
        );
        assert!(crate::spawn::recorded().is_empty(), "nothing launched");
        h.state.close_dialog_at(h.state.dialogs.views.len() - 1);
    };

    h.state
        .file_command(DesktopCommand::AllowLaunching, path.clone(), &facts);
    asked(&mut h);

    create(&mut h.state, dir.clone(), Default::default(), None);
    let mut icon = file("tool.desktop");
    icon.path = path.clone();
    icon.target = Target::Open(path.clone());
    icon.allow_launching = true;
    h.state.desktop.as_mut().unwrap().entries.push(icon);
    h.state.desktop_command(
        DesktopCommand::AllowLaunching,
        Some(desktop::IconId::File(path.clone())),
    );
    asked(&mut h);
}

#[test]
fn a_text_files_menu_compresses_it_past_a_taken_zip_and_copies_its_path() {
    use DesktopCommand::*;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("menu-compress");
    std::fs::create_dir_all(&dir).unwrap();
    create(&mut h.state, dir.clone(), Default::default(), None);
    for name in ["notes.txt", "notes.zip"] {
        let mut icon = file(name);
        icon.path = dir.join(name);
        icon.target = Target::Open(icon.path.clone());
        h.state.desktop.as_mut().unwrap().entries.push(icon);
    }
    let txt = (h.state.desktop.as_ref().unwrap().entries.iter())
        .position(|e| e.name == "notes.txt")
        .unwrap();
    let (items, commands) = h.state.icon_menu_rows(txt).unwrap();
    let at = commands
        .iter()
        .position(|c| *c == Some(Compress))
        .expect("Compress to");
    assert!(
        matches!(&items[at], MenuItem::Entry { label, .. } if label == "Compress to 'notes (2).zip'")
    );
    assert_eq!(commands[at + 1], Some(SendTo));
    assert!(commands.contains(&Some(CopyAsPath)));
    let zip = (h.state.desktop.as_ref().unwrap().entries.iter())
        .position(|e| e.name == "notes.zip")
        .unwrap();
    let (_, commands) = h.state.icon_menu_rows(zip).unwrap();
    assert!(
        !commands.contains(&Some(Compress)),
        "a zip is not compressed again"
    );

    let path = dir.join("notes.txt");
    h.state
        .desktop_command(CopyAsPath, Some(desktop::IconId::File(path.clone())));
    h.run_for(20);
    let copied: Vec<String> = (h.state.panels.history.history.labelled(|_| true))
        .into_iter()
        .map(|(_, label)| label)
        .collect();
    assert_eq!(copied, [reprisefs::ops::shell_paths([path.as_path()])]);
}

#[test]
fn a_picture_that_turns_in_its_file_has_the_rotate_rows_and_a_text_file_has_none() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("menu-rotate");
    std::fs::create_dir_all(&dir).unwrap();
    create(&mut h.state, dir.clone(), Default::default(), None);
    for (name, rotates) in [
        ("a.jpg", true),
        ("b.png", true),
        ("c.svg", false),
        ("d.txt", false),
    ] {
        let mut icon = file(name);
        icon.path = dir.join(name);
        icon.target = Target::Open(icon.path.clone());
        let entries = &mut h.state.desktop.as_mut().unwrap().entries;
        entries.push(icon);
        let at = entries.len() - 1;
        let (_, commands) = h.state.icon_menu_rows(at).unwrap();
        for cw in [true, false] {
            let row = commands.contains(&Some(DesktopCommand::Rotate(cw)));
            assert_eq!(row, rotates, "{name}");
        }
    }
}

#[test]
fn a_broken_links_icon_is_drawn_with_the_mark_and_a_live_links_is_not() {
    let (mut h, _) = desktop_in("desktop-broken-link", &["a.txt"]);
    let at = icon(&h, "a.txt");
    let red = |p: &&u32| (**p >> 16) & 0xff > 0xc0 && **p & 0xff < 0x30 && (**p >> 8) & 0xff < 0x30;
    let marks = [1, 2].map(|scale| {
        let output = h.state.scene.outputs()[0].clone();
        let to = smithay::output::Scale::Integer(scale);
        output.change_current_state(None, None, Some(to), None);
        h.state.update_layout();
        let px = crate::desktop::ICON_PX * scale;
        let mut plain = reprisekit::raster::Canvas::new(px as u32, px as u32);
        plain.pixels.fill(0xff20_a040);
        h.state.icons.put_file("/icon.png", px, Some(plain));
        [(false, false), (true, false), (true, true)].map(|(shortcut, broken)| {
            let entry = &mut h.state.desktop.as_mut().unwrap().entries[at];
            (entry.shortcut, entry.broken) = (shortcut, broken);
            entry.icon = "/icon.png".into();
            h.state.relayout_desktop();
            let node = h.state.desktop.as_ref().unwrap().nodes[at];
            let cell = h.state.scene.buffer_canvas(node).expect("a drawn cell");
            cell.iter().filter(red).count()
        })
    });
    let [[file, live, broken], [.., broken_at_2]] = marks;
    assert_eq!([file, live], [0, 0]);
    assert!(broken > 20, "the mark is on the icon");
    assert!(
        broken_at_2 > 3 * broken,
        "the mark keeps its size at scale 2: {broken} and {broken_at_2} pixels"
    );
}

#[test]
fn songs_alone_or_videos_alone_play_and_go_on_the_playlist_through_explorer() {
    use DesktopCommand::{Enqueue, Play};
    crate::spawn::record();
    let names = ["a.mp3", "b.mp3", "c.mkv", "d.txt"];
    let (mut h, desk) = desktop_in("desktop-play", &names);
    let player = "[Desktop Entry]\nType=Application\nName=VLC\nExec=vlc %U\nMimeType=audio/mpeg;\n";
    let id = "vlc.desktop".parse().expect("an id");
    h.state.app_index = vec![reprisefs::apps::parse_desktop(player, &id).expect("VLC")];
    let mut rows = |picked: &[&str]| {
        let set: Vec<usize> = picked.iter().map(|n| icon(&h, n)).collect();
        h.state.desktop.as_mut().unwrap().selection.set = set.iter().copied().collect();
        let (_, commands) = h
            .state
            .icon_menu_rows(*set.last().expect("an icon"))
            .unwrap();
        [Play, Enqueue].map(|c| commands.contains(&Some(c)))
    };
    assert_eq!(rows(&["a.mp3"]), [true, true]);
    assert_eq!(rows(&["a.mp3", "b.mp3"]), [true, true]);
    assert_eq!(rows(&["c.mkv"]), [true, false], "no program for it");
    assert_eq!(rows(&["a.mp3", "c.mkv"]), [false, false]);
    assert_eq!(rows(&["a.mp3", "d.txt"]), [false, false]);
    assert_eq!(rows(&["d.txt"]), [false, false]);

    rows(&["a.mp3", "b.mp3"]);
    let (paths, mime) = h.state.playable(icon(&h, "b.mp3")).expect("songs");
    assert_eq!(paths, [desk.join("a.mp3"), desk.join("b.mp3")]);
    assert_eq!(mime, "audio/mpeg");
    for cmd in [Play, Enqueue] {
        h.state
            .desktop_command(cmd, Some(desktop::IconId::File(desk.join("a.mp3"))));
    }
    assert_eq!(
        crate::spawn::recorded(),
        ["reprise-explorer", "reprise-explorer"]
    );

    let at = icon(&h, "a.mp3");
    h.state.desktop.as_mut().unwrap().entries[at].broken = true;
    assert_eq!(h.state.playable(at), None, "a link to nothing");
}

#[test]
fn edit_as_text_and_add_to_start_menu_are_for_launchers_only() {
    let names = ["photo.jpg", "stuff.zip"];
    let entry = "[Desktop Entry]\nType=Application\nName=Tool\nExec=true\n";
    let (mut h, desk) = desktop_in("edit-text", &names);
    reprisefs::apps::write_launcher(&desk.join("tool.desktop"), entry).unwrap();
    h.state.rescan_desktop();
    let view = h.state.desktop.as_mut().unwrap();
    view.selection.set = (0..view.entries.len()).collect();
    let at = icon(&h, "tool.desktop");
    assert!(h.state.aimed_files(at).contains(&desk.join("photo.jpg")));
    assert_eq!(h.state.aimed_launchers(at), [desk.join("tool.desktop")]);

    let start = |h: &mut crate::harness::Harness, at| {
        let (_, rows) = h.state.icon_menu_rows(at).unwrap();
        let row = |r: &DesktopCommand| matches!(r, DesktopCommand::StartMenu(_));
        rows.into_iter().flatten().find(row)
    };
    assert_eq!(start(&mut h, at), None, "for one file at a time");
    h.state.desktop.as_mut().unwrap().selection.set = [at].into();
    assert_eq!(start(&mut h, at), Some(DesktopCommand::StartMenu(true)));
    let photo = icon(&h, "photo.jpg");
    h.state.desktop.as_mut().unwrap().selection.set = [photo].into();
    assert_eq!(start(&mut h, photo), None, "it starts nothing");
}

#[test]
fn a_trusted_launcher_that_breaks_a_rule_says_why_and_runs_nothing() {
    use std::os::unix::fs::PermissionsExt;
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("launcher-link");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let real = bin.join("real");
    std::fs::write(&real, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
    let link = bin.join("tool");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let path = dir.join("tool.desktop");
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Tool\nExec={}\n",
        link.display()
    );
    std::fs::write(&path, text).unwrap();
    crate::harness::trust_launcher(&path);
    let facts = crate::desktop::file_facts(&path);
    let Target::Launch(entry) = facts.target.clone() else {
        panic!("a launcher: {:?}", facts.target);
    };
    let said = |h: &mut crate::harness::Harness| {
        let d = &h.state.dialogs.views.last().expect("the error box").dialog;
        assert!(
            d.text
                .contains("Reprise cannot run 'Tool' safely: its program is behind a link"),
            "{}",
            d.text
        );
        assert!(d.text.contains(&*link.to_string_lossy()), "{}", d.text);
        assert!(crate::spawn::recorded().is_empty(), "nothing ran");
        h.state.close_dialog_at(h.state.dialogs.views.len() - 1);
    };

    h.state.open_found(&facts);
    said(&mut h);

    h.state
        .run_action(&crate::config::Action::LaunchFile(entry), 0);
    said(&mut h);
}

#[test]
fn a_menu_entry_whose_folder_is_gone_says_so() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let gone = crate::harness::scratch().join("gone-folder");
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Gone\nExec=true\nPath={}\n",
        gone.display()
    );
    let entry = reprisefs::apps::parse_desktop(&text, &"gone.desktop".parse().unwrap()).unwrap();
    h.state.launch_entry(&entry);
    let d = &h.state.dialogs.views.last().expect("the error box").dialog;
    assert!(
        d.text.contains(&format!(
            "the folder it starts in, {}, isn't an absolute path to an existing folder.",
            gone.display()
        )),
        "{}",
        d.text
    );
}

#[test]
fn a_menu_entry_of_an_appimage_that_is_gone_offers_to_go_from_the_menu() {
    use crate::dialog::Outcome;
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let file = crate::harness::scratch().join("gone-tool.AppImage");
    let entry = reprisefs::appimage::entry_path(&file).expect("a data home");
    std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
    std::fs::write(&entry, "").unwrap();
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Tool\nExec=xdg-open {}\n",
        file.display()
    );
    let app = reprisefs::apps::parse_desktop(&text, &"tool.desktop".parse().unwrap()).unwrap();
    h.state.launch_entry(&app);
    assert_eq!(
        asked(&h),
        [Outcome::RemoveFromStart(file.clone()), Outcome::Close]
    );
    let d = &h.state.dialogs.views.last().unwrap().dialog;
    assert!(d.text.contains("gone-tool.AppImage"), "{}", d.text);
    assert!(d.message_buttons()[1].2, "Enter cancels");
    assert!(entry.exists(), "it stays until Remove");
    h.state.remove_from_start(file);
    assert!(!entry.exists());
    assert_eq!(crate::spawn::recorded(), Vec::<String>::new());
}

/// An executable AppImage in the scratch folder and its Start menu entry, for plain text files.
fn appimage_for_text(name: &str) -> (PathBuf, apps::AppEntry) {
    use std::os::unix::fs::PermissionsExt;
    let image = crate::harness::scratch().join(name);
    std::fs::write(&image, b"\x7fELF").unwrap();
    std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o755)).unwrap();
    let entry = reprisefs::appimage::entry_path(&image).expect("a data home");
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=CAD\nMimeType=text/plain;\nExec=xdg-open {}\n",
        image.display()
    );
    let id = entry.file_name().unwrap().to_str().unwrap();
    let app = apps::parse_desktop(&text, &id.parse().unwrap()).unwrap();
    (image, app)
}

fn asked_to_open_in(h: &crate::harness::Harness) -> (PathBuf, Vec<PathBuf>) {
    match &asked(h)[..] {
        [
            crate::dialog::Outcome::OpenIn {
                open, allow: None, ..
            },
            crate::dialog::Outcome::Close,
        ] => (open.image.clone(), open.docs.clone()),
        other => panic!("the AppImage's question: {other:?}"),
    }
}

#[test]
fn a_file_opened_in_an_appimage_of_the_menu_waits_for_the_appimages_question() {
    use reprisefs::program::Confirm;
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    create(&mut h.state, "/d".into(), Default::default(), None);
    let types = apps::MimeDb::parse(["50:text/plain:*.txt\n"]);
    h.state.desktop.as_mut().unwrap().mime = types.into();
    let (image, app) = appimage_for_text("cad.AppImage");
    let docs = ["note.txt", "list.txt"].map(|n| crate::harness::scratch().join(n));
    for doc in &docs {
        std::fs::write(doc, "text").unwrap();
    }
    h.state.app_index = vec![app.clone()];
    h.state.config.confirm_scripts = true;

    h.state.open_files_in(app, docs.to_vec());
    assert_eq!(asked_to_open_in(&h), (image.clone(), docs.to_vec()));
    let d = &h.state.dialogs.views.last().unwrap().dialog;
    assert!(d.text.contains("cad.AppImage"), "{}", d.text);

    h.state.close_all_dialogs();
    h.state.open_document(&docs[0], None, Confirm::Ask, false);
    assert_eq!(
        asked_to_open_in(&h),
        (image.clone(), docs[..1].to_vec()),
        "as the default program"
    );

    h.state.close_all_dialogs();
    h.state.print_or_edit(docs.to_vec(), false);
    assert_eq!(
        asked_to_open_in(&h),
        (image, docs.to_vec()),
        "Edit asks once for all"
    );
    assert_eq!(crate::spawn::recorded(), Vec::<String>::new());
}

#[test]
fn an_appimage_of_the_menu_takes_files_dropped_on_its_icon() {
    use crate::dragview::{DragSource, DropTarget};
    use reprisefs::ops::DropOp;
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    create(&mut h.state, "/d".into(), Default::default(), None);
    let (image, app) = appimage_for_text("drop.AppImage");
    h.state.config.confirm_scripts = true;
    h.state.desktop.as_mut().unwrap().entries = vec![
        DesktopEntry {
            target: Target::Run(image.clone(), reprisefs::program::Program::Binary),
            path: image.clone(),
            ..file("drop.AppImage")
        },
        file("a.txt"),
    ];
    h.state.relayout_desktop();
    let c = h.state.desktop.as_ref().unwrap().cells[0];
    let at = (f64::from(c.x + c.width / 2), f64::from(c.y + c.height / 2)).into();
    let path = PathBuf::from("/d/a.txt");
    let files = [DragSource::Icon {
        id: desktop::IconId::File(path.clone()),
        path: path.clone(),
        name: "a.txt".into(),
    }];
    let launches = |h: &crate::harness::Harness| match h.state.drop_target_at(&files, at) {
        Some(DropTarget::Launch { app, .. }) => Some(app.name.clone()),
        _ => None,
    };
    h.state.app_index = Vec::new();
    assert_eq!(launches(&h), None, "one not in the Start menu");
    h.state.app_index = vec![app];
    assert_eq!(launches(&h).as_deref(), Some("CAD"));
    let target = h.state.drop_target_at(&files, at).unwrap();
    h.state.perform_all(&files, &target, DropOp::Copy);
    assert_eq!(asked_to_open_in(&h), (image.clone(), vec![path.clone()]));

    h.state.close_all_dialogs();
    let copy = h.state.app_index.first().unwrap().clone();
    h.state.app_index = Vec::new();
    let entries = &mut h.state.desktop.as_mut().unwrap().entries;
    entries[0].target = Target::Launch(Box::new(copy));
    entries[0].path = "/d/CAD.desktop".into();
    assert_eq!(launches(&h).as_deref(), Some("CAD"), "its entry's copy");
    let target = h.state.drop_target_at(&files, at).unwrap();
    h.state.perform_all(&files, &target, DropOp::Copy);
    assert_eq!(asked_to_open_in(&h), (image, vec![path]));
    assert_eq!(crate::spawn::recorded(), Vec::<String>::new());
}

#[test]
fn a_shortcut_to_a_file_that_is_gone_says_so() {
    use reprisefs::program::Confirm;
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let file = crate::harness::scratch().join("gone-without-entry.AppImage");
    h.state.open_document(&file, None, Confirm::Ask, false);
    assert!(last_box(&h).contains("the file is not there"));
    assert_eq!(asked(&h), [crate::dialog::Outcome::Close]);
    assert_eq!(crate::spawn::recorded(), Vec::<String>::new());
}

#[test]
fn a_wine_programs_entry_offers_to_go_once_its_folder_is_gone() {
    use crate::dialog::{Outcome, Pin};
    use crate::startmenu::Uninstall;
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let folder = crate::harness::scratch().join("drive_c/Npp");
    std::fs::create_dir_all(&folder).unwrap();
    let text = |name: &str| {
        let folder = folder.display();
        format!("[Desktop Entry]\nType=Application\nName={name}\nExec=sh C:x.lnk\nPath={folder}\n")
    };
    let apps = reprisexdg::data_home()
        .expect("a data home")
        .join("applications");
    std::fs::create_dir_all(apps.join("wine/Programs")).unwrap();
    let file = apps.join("wine/Programs/Npp.desktop");
    std::fs::write(&file, text("Npp")).unwrap();
    std::fs::write(apps.join("own-npp.desktop"), text("Own")).unwrap();
    let shared = crate::harness::scratch().join("srv-apps");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("all.desktop"), text("Shared")).unwrap();
    std::os::unix::fs::symlink(&shared, apps.join("wine/shared")).unwrap();
    let packaged = crate::harness::scratch().join("usr-apps");
    std::fs::create_dir_all(&packaged).unwrap();
    std::fs::write(packaged.join("tool.desktop"), text("Tool")).unwrap();
    std::fs::write(apps.join("tool.desktop"), text("My Tool")).unwrap();
    let (index, files) = reprisefs::apps::scan_files(&[apps.clone(), packaged]);
    let named = |name: &str| index.iter().find(|a| a.name == name).unwrap().clone();
    let (npp, own, shared) = (named("Npp"), named("Own"), named("Shared"));
    let offers = crate::startmenu::uninstall_offers(&files);
    assert_eq!(offers[&npp.id], Uninstall::Entry, "Remove from Start Menu");
    assert_eq!(offers[&own.id], Uninstall::Entry, "written by hand");
    assert_eq!(offers[&shared.id], Uninstall::Absent, "below a link");
    let changed = named("My Tool").id;
    assert_eq!(
        offers[&changed],
        Uninstall::Absent,
        "the packaged one would come back"
    );
    h.state.app_files = files;
    assert_eq!(h.state.own_entry(&npp.id), Some(file.clone()));
    assert_eq!(
        h.state.own_entry(&shared.id),
        None,
        "Remove bins no shared file"
    );

    h.state.launch_app(&npp);
    assert!(h.state.dialogs.views.is_empty());
    assert_eq!(crate::spawn::recorded().len(), 1, "all is there");
    std::fs::remove_dir_all(&folder).unwrap();
    h.state.launch_app(&npp);
    assert_eq!(crate::spawn::recorded().len(), 1, "nothing starts");
    let said = last_box(&h);
    assert!(said.contains(&folder.display().to_string()), "{said}");
    assert!(said.ends_with("remove this entry from the Start menu?"));
    let remove = Outcome::RemovePin(Pin::Entry(file));
    assert_eq!(asked(&h), [remove, Outcome::Close]);
    h.state.close_all_dialogs();
    h.state.launch_app(&shared);
    let said = last_box(&h);
    assert!(!said.contains("remove this entry"), "{said}");
}

/// The start folder stays, as a program in use leaves files there; the uninstaller took the
/// shortcuts.
#[test]
fn the_entries_a_wine_program_left_go_in_one_step_and_no_other_does() {
    use crate::dialog::{Outcome, Pin};
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let prefix = crate::harness::scratch().join("wine-left");
    let _bin = reprisefs::trash::TempBin::at(&prefix);
    let menu = prefix.join("drive_c/Menu/PuTTY");
    std::fs::create_dir_all(&menu).unwrap();
    std::fs::create_dir_all(prefix.join("dosdevices")).unwrap();
    std::os::unix::fs::symlink("../drive_c", prefix.join("dosdevices/c:")).unwrap();
    std::fs::write(menu.join("Kept.lnk"), "").unwrap();
    std::fs::write(menu.join("Pageant.lnk"), "").unwrap();
    let apps = reprisexdg::data_home()
        .expect("a data home")
        .join("applications");
    let folder = apps.join("wine/Programs/PuTTY");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(apps.join("wine/Programs/Other")).unwrap();
    let write = |file: &str, name: &str| {
        let (prefix, menu) = (prefix.display(), menu.display());
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nPath={menu}\n\
             Exec=env WINEPREFIX=\"{prefix}\" sh/../wine C:\\\\\\\\Menu\\\\\\\\PuTTY\\\\\\\\{name}.lnk\n"
        );
        std::fs::write(apps.join(file), text).unwrap();
        apps.join(file)
    };
    let psftp = write("wine/Programs/PuTTY/PSFTP.desktop", "PSFTP");
    let puttygen = write("wine/Programs/PuTTY/PuTTYgen.desktop", "PuTTYgen");
    let pageant = write("wine/Programs/PuTTY/Pageant.desktop", "Pageant");
    let kept = write("wine/Programs/PuTTY/Kept.desktop", "Kept");
    let other = write("wine/Programs/Other/Other.desktop", "Other");
    let top = write("wine/Programs/Top.desktop", "Top");
    let by_hand = write("PuTTY-by-hand.desktop", "ByHand");
    let (index, files) = reprisefs::apps::scan_files(std::slice::from_ref(&apps));
    h.state.app_index = index;
    h.state.app_files = files;
    let named = |h: &crate::harness::Harness, name: &str| {
        let mut apps = h.state.app_index.iter();
        apps.find(|a| a.name == name).unwrap().clone()
    };

    let app = named(&h, "Kept");
    h.state.launch_app(&app);
    assert!(h.state.dialogs.views.is_empty(), "its shortcut is there");
    assert_eq!(crate::spawn::recorded().len(), 1);
    for (name, file) in [("Top", &top), ("ByHand", &by_hand), ("Other", &other)] {
        let app = named(&h, name);
        h.state.launch_app(&app);
        assert!(last_box(&h).ends_with("remove this entry from the Start menu?"));
        let alone = Outcome::RemovePin(Pin::Entry(file.clone()));
        assert_eq!(asked(&h), [alone, Outcome::Close], "{name}");
        h.state.dismiss_dialog();
    }

    std::fs::remove_file(menu.join("Pageant.lnk")).unwrap();
    let app = named(&h, "PSFTP");
    h.state.launch_app(&app);
    assert_eq!(crate::spawn::recorded().len(), 1, "nothing starts");
    let said = last_box(&h);
    assert!(said.contains("These 3 entries"), "{said}");
    assert!(said.contains("Pageant\nPSFTP\nPuTTYgen\n"), "{said}");
    let d = &h.state.dialogs.views.last().unwrap().dialog;
    assert!(d.message_buttons()[1].2, "Enter cancels");
    let Outcome::RemovePin(Pin::Leftovers(left)) = asked(&h).remove(0) else {
        panic!("{:?}", asked(&h));
    };
    // Pageant is installed again while the box is up.
    std::fs::write(menu.join("Pageant.lnk"), "").unwrap();
    h.state.close_all_dialogs();
    h.state.recycle_leftovers(left);
    for gone in [&psftp, &puttygen] {
        assert!(!gone.exists(), "{}", gone.display());
    }
    for stays in [&pageant, &kept, &other, &top, &by_hand] {
        assert!(stays.exists(), "{}", stays.display());
    }
}

#[test]
fn a_button_whose_program_is_gone_offers_to_go_and_stays_once_it_is_back() {
    use crate::dialog::{Outcome, Pin};
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("gone-pins");
    let quick = dir.join("quick");
    std::fs::create_dir_all(&quick).unwrap();
    let (program, file) = (dir.join("zilla"), dir.join("Tool.AppImage"));
    let text = |name: &str, exec: &str| {
        format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n")
    };
    let zilla = text("Zilla", &format!("{} --go", program.display()));
    std::fs::write(quick.join("a.desktop"), zilla).unwrap();
    let tool = text("Tool", &format!("xdg-open {}", file.display()));
    std::fs::write(quick.join("b.desktop"), tool).unwrap();
    h.state.quicklaunch = crate::quicklaunch::scan(&quick, "foot").items;

    for (button, name, says) in [
        (0, "a", "the program is not there"),
        (1, "b", "Tool.AppImage"),
    ] {
        h.state.run_quick(button);
        assert!(last_box(&h).contains(says), "{}", last_box(&h));
        assert!(last_box(&h).ends_with("remove this button?"));
        let pin = Pin::Button(format!("{name}.desktop"));
        assert_eq!(asked(&h), [Outcome::RemovePin(pin), Outcome::Close]);
        let d = &h.state.dialogs.views.last().unwrap().dialog;
        assert!(d.message_buttons()[1].2, "Enter cancels");
        h.state.dismiss_dialog();
    }
    assert_eq!(crate::spawn::recorded(), Vec::<String>::new());

    std::fs::write(&program, "").unwrap();
    h.state.run_quick(0);
    assert!(h.state.dialogs.views.is_empty());
    assert_eq!(crate::spawn::recorded().len(), 1, "back after an update");

    crate::fsjobs::setup(&mut h.state);
    h.state.fsjobs.hold_start_threads(true);
    h.state.run_quick(0);
    assert_eq!(crate::spawn::recorded().len(), 2, "every thread is busy");
    h.state.fsjobs.hold_start_threads(false);
    h.state.fsjobs.refuse_threads = true;
    h.state.run_quick(0);
    assert_eq!(crate::spawn::recorded().len(), 3, "no thread starts");
}

#[test]
fn a_box_about_a_program_shows_its_name_as_one_short_line() {
    let name = format!("Zilla\n\u{202e}{}", "x".repeat(200));
    let pin = crate::dialog::Pin::Button("a.desktop".into());
    let d = crate::dialog::Dialog::ask_remove_pin(&name, &reprisefs::apps::Gone::Program, pin);
    assert_eq!(d.title, format!("Zilla{}", "x".repeat(75)));
    assert!(d.text.contains(&d.title) && !d.text.contains(&"x".repeat(76)));
}

#[test]
fn a_launcher_that_is_a_symlink_is_refused_and_its_target_left_alone() {
    use reprisefs::program::Confirm;
    use std::os::unix::fs::PermissionsExt;
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("open-launcher-link");
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("target.txt");
    std::fs::write(
        &target,
        "[Desktop Entry]\nType=Application\nName=Calc\nExec=true\n",
    )
    .unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
    let link = dir.join("calc.desktop");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert_eq!(
        reprisefs::apps::launchable(&link),
        reprisefs::apps::Launchable::Refused
    );
    h.state.open_document(&link, None, Confirm::Ask, false);
    let d = &h
        .state
        .dialogs
        .views
        .last()
        .expect("a box saying why")
        .dialog;
    assert!(d.text.contains("can't allow"), "{}", d.text);
    assert!(crate::spawn::recorded().is_empty(), "no Notepad");
    let digest = [0; 32];
    assert!(reprisefs::apps::allow_shown(&link, &digest).is_err());
    let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o600, "the target's mode is kept");
    assert!(
        reprisefs::apps::read_trusted(&target).is_none(),
        "and it is not marked"
    );
}

#[test]
fn a_launcher_too_long_to_show_whole_offers_open_as_text_and_no_allow_launching() {
    use crate::dialog::{Outcome, Style};
    use reprisefs::program::Confirm;
    use reprisekit::controls::{form, msgbox};
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("open-launcher-long");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.desktop");
    let exec = format!("true{}", " --flag".repeat(100));
    let text = format!("[Desktop Entry]\nType=Application\nName=Long\nExec={exec}\n");
    std::fs::write(&path, text).unwrap();

    h.state.open_document(&path, None, Confirm::Ask, false);
    let v = h.state.dialogs.views.last_mut().expect("the launcher box");
    let Style::Form(f) = &mut v.dialog.style else {
        panic!("the launcher box is a form");
    };
    let shown: String = (f.open_page_mut().items.iter())
        .filter_map(|it| match &it.control {
            form::Control::Lines(l) => Some(l.join(" ")),
            form::Control::Button { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("|");
    assert!(shown.contains("too long to show"), "{shown}");
    assert!(shown.ends_with("|Open as &Text|Cancel"), "{shown}");
    let as_text = f.event(form::Event::Pressed(msgbox::button_id(0)));
    assert_eq!(
        as_text,
        Outcome::Launcher {
            path: path.clone(),
            allow: None
        }
    );
    h.state.apply_dialog(as_text);
    assert_eq!(crate::spawn::recorded(), ["reprise-notepad"]);
    assert!(reprisefs::apps::read_trusted(&path).is_none(), "not marked");
}

#[test]
fn a_file_whose_icon_name_never_decodes_wears_the_next_name() {
    use reprisekit::icontheme::{IconCache, IconTheme};
    let root = crate::icon::svg_theme(
        &["image-x-generic"],
        &["image-png", "gnome-mime-image-png", "text-x-generic"],
    );
    let desk = root.join("Desktop");
    std::fs::create_dir_all(&desk).unwrap();
    std::fs::write(desk.join("photo.png"), "").unwrap();
    let mut h = crate::harness::Harness::new();
    crate::fsjobs::setup(&mut h.state);
    h.output("TEST-1", 1024, 768);
    h.state.icons = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    create(&mut h.state, desk, Default::default(), None);
    h.state.rescan_desktop();
    let worn = |h: &crate::harness::Harness| {
        let view = h.state.desktop.as_ref()?;
        let i = view.entries.iter().position(|e| e.name == "photo.png")?;
        let drawn = view.drawn.get(i)?.as_ref().map(|k| k.icon.to_string());
        Some((view.entries[i].icon.clone(), drawn))
    };
    let want = "image-x-generic".to_string();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while worn(&h) != Some((want.clone(), Some(want.clone()))) {
        assert!(
            std::time::Instant::now() < end,
            "the file wears and draws {want}: {:?}",
            worn(&h)
        );
        h.run_for(5);
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_new_item_the_desktop_refuses_says_why_in_an_error_box() {
    use std::os::unix::fs::PermissionsExt;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let desk = crate::harness::scratch().join("desktop-new-refused");
    std::fs::create_dir_all(&desk).unwrap();
    crate::desktopview::create(&mut h.state, desk.clone(), Default::default(), None);
    std::fs::set_permissions(&desk, std::fs::Permissions::from_mode(0o555)).unwrap();
    for (cmd, title) in [
        (DesktopCommand::NewFolder, "New Folder"),
        (DesktopCommand::NewTextDocument, "New Text Document"),
        (
            DesktopCommand::NewCompressedFolder,
            "New Compressed (zipped) Folder",
        ),
    ] {
        h.state.desktop_command(cmd, None);
        let shown = &h.state.dialogs.views.last().expect("an error box").dialog;
        assert_eq!(shown.title, title);
        assert!(
            shown.text.starts_with(&format!("Cannot create {title}: ")),
            "{}",
            shown.text
        );
        h.state.apply_dialog(crate::dialog::Outcome::Close);
    }
    std::fs::set_permissions(&desk, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(std::fs::read_dir(&desk).unwrap().count(), 0);
}

#[test]
fn new_compressed_folder_makes_an_empty_zip_past_a_taken_name_and_begins_its_rename() {
    let taken = "New Compressed (zipped) Folder.zip";
    let (mut h, desk) = desktop_in("desktop-new-zip", &[taken]);
    h.state
        .desktop_command(DesktopCommand::NewCompressedFolder, None);
    let made = desk.join("New Compressed (zipped) Folder (2).zip");
    assert_eq!(
        std::fs::read(&made).unwrap(),
        reprisefs::zipwrite::EMPTY_ZIP
    );
    let view = h.state.desktop.as_ref().unwrap();
    let (i, _) = view.rename.as_ref().expect("the new zip's rename begins");
    assert_eq!(view.entries[*i].path, made);
    assert_eq!(view.selection.set, BTreeSet::from([*i]));
}

#[test]
fn a_new_folder_takes_the_next_name_when_a_stale_listing_missed_one() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let desk = crate::harness::scratch().join("desktop-new-stale");
    std::fs::create_dir_all(desk.join("New Folder")).unwrap();
    crate::desktopview::create(&mut h.state, desk.clone(), Default::default(), None);
    h.state.desktop_command(DesktopCommand::NewFolder, None);
    assert!(desk.join("New Folder (2)").is_dir());
    assert!(h.state.dialogs.views.is_empty());
}

#[test]
fn a_new_folder_is_selected_in_rename_and_ctrl_z_undoes_the_rename_then_the_folder() {
    const CTRL: u32 = 29;
    const Z: u32 = 44;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let desk = crate::harness::scratch().join("desktop-new-rename");
    std::fs::create_dir_all(&desk).unwrap();
    create(&mut h.state, desk.clone(), Default::default(), None);
    h.state.desktop_command(DesktopCommand::NewFolder, None);

    let view = h.state.desktop.as_mut().unwrap();
    let (i, edit) = view
        .rename
        .as_mut()
        .expect("the new folder's rename begins");
    let i = *i;
    assert_eq!(view.entries[i].name, "New Folder");
    assert_eq!(
        view.selection.set,
        BTreeSet::from([i]),
        "the new folder alone selected"
    );
    edit.set_text("Plans");
    h.state.commit_rename();
    assert!(desk.join("Plans").is_dir());
    let head = h.state.desktop.as_ref().unwrap().undos.head();
    let menu = desktop_menu(
        Pastable::Nothing,
        true,
        head.map(|(id, l)| (id, l, true)),
        false,
    );
    assert_eq!(menu.1[7], head.map(|(id, _)| DesktopCommand::Undo(id)));
    assert!(matches!(
        &menu.0[7],
        MenuItem::Entry { label, shortcut: Some(keys), .. } if label == "Undo Rename" && keys == "Ctrl+Z"
    ));

    let undo = |h: &mut crate::harness::Harness| {
        h.key(CTRL, true);
        h.key(Z, true);
        h.key(Z, false);
        h.key(CTRL, false);
    };
    undo(&mut h);
    assert!(desk.join("New Folder").is_dir(), "the rename undone first");
    assert!(!desk.join("Plans").exists());
    undo(&mut h);
    assert!(!desk.join("New Folder").exists(), "then the new folder");
    assert_eq!(h.state.desktop.as_ref().unwrap().undos.label(), None);
    assert!(h.state.dialogs.views.is_empty());
}

fn ctrl_z(h: &mut crate::harness::Harness) {
    chord(h, &[CTRL], 44);
}

/// Evdev codes of the keys the desktop key tests press.
const CTRL: u32 = 29;
const SHIFT: u32 = 42;
const SPACE: u32 = 57;
const DOWN: u32 = 108;
const T: u32 = 20;
const O: u32 = 24;

fn chord(h: &mut crate::harness::Harness, mods: &[u32], code: u32) {
    for &m in mods {
        h.key(m, true);
    }
    h.key(code, true);
    h.key(code, false);
    for &m in mods.iter().rev() {
        h.key(m, false);
    }
}

fn selected_names(h: &crate::harness::Harness) -> Vec<&str> {
    let v = h.state.desktop.as_ref().unwrap();
    v.selection
        .set
        .iter()
        .map(|&i| v.entries[i].name.as_str())
        .collect()
}

#[test]
fn shift_down_extends_the_desktop_selection_and_ctrl_space_flips_the_focused_icon() {
    let files = ["a.txt", "b.txt", "c.txt", "d.txt"];
    let cells = [("a.txt", 0), ("c.txt", 1), ("d.txt", 2), ("b.txt", 3)]
        .map(|(name, row)| (name.to_string(), (3, row)));
    let (mut h, _desk) = desktop_saved("desktop-shift-arrows", &files, cells.into());
    h.state.select_icon(Some(icon(&h, "a.txt")));
    chord(&mut h, &[SHIFT], DOWN);
    chord(&mut h, &[SHIFT], DOWN);
    assert_eq!(
        selected_names(&h),
        ["a.txt", "c.txt", "d.txt"],
        "the range runs down the column, not by name"
    );

    chord(&mut h, &[CTRL], DOWN);
    assert_eq!(
        selected_names(&h),
        ["a.txt", "c.txt", "d.txt"],
        "Ctrl+Down moves the focus alone"
    );
    let focus = h.state.desktop.as_ref().unwrap().selection.focus;
    assert_eq!(focus, Some(icon(&h, "b.txt")));
    chord(&mut h, &[CTRL], SPACE);
    assert_eq!(selected_names(&h), files);
    chord(&mut h, &[CTRL], SPACE);
    assert_eq!(selected_names(&h), ["a.txt", "c.txt", "d.txt"]);

    chord(&mut h, &[], DOWN);
    assert_eq!(
        selected_names(&h).len(),
        1,
        "a plain arrow selects one icon"
    );
}

#[test]
fn ctrl_space_with_no_focus_flips_the_first_icon_down_the_columns() {
    let cells = [("b.txt", (0, 0)), ("a.txt", (3, 3))].map(|(n, at)| (n.to_string(), at));
    let (mut h, _desk) = desktop_saved(
        "desktop-ctrl-space-first",
        &["a.txt", "b.txt"],
        cells.into(),
    );
    h.state.select_icon(None);
    assert_eq!(h.state.desktop.as_ref().unwrap().selection.focus, None);
    assert_ne!(
        icon(&h, "b.txt"),
        0,
        "the first on screen is not the first entry"
    );
    chord(&mut h, &[CTRL], SPACE);
    assert_eq!(selected_names(&h), ["b.txt"]);
}

#[test]
fn typing_on_the_desktop_selects_the_next_icon_whose_label_starts_with_it() {
    let files = ["alpha.txt", "tea.txt", "todo.txt", "zebra.txt"];
    let (mut h, _desk) = desktop_in("desktop-type-ahead", &files);
    h.state.select_icon(Some(icon(&h, "zebra.txt")));
    chord(&mut h, &[SHIFT], T);
    assert_eq!(
        selected_names(&h),
        ["tea.txt"],
        "the search wraps and ignores case"
    );
    chord(&mut h, &[], O);
    assert_eq!(selected_names(&h), ["todo.txt"], "a prefix narrows it");
    chord(&mut h, &[CTRL], T);
    assert_eq!(selected_names(&h), ["todo.txt"], "Ctrl+T is no letter");
}

fn desktop_in(name: &str, files: &[&str]) -> (crate::harness::Harness, std::path::PathBuf) {
    desktop_saved(name, files, BTreeMap::new())
}

fn desktop_saved(
    name: &str,
    files: &[&str],
    positions: BTreeMap<String, (i32, i32)>,
) -> (crate::harness::Harness, std::path::PathBuf) {
    desktop_saved_with(name, files, positions, |_| {})
}

/// [`desktop_saved`] with `prep` run on the harness before the desktop is made.
fn desktop_saved_with(
    name: &str,
    files: &[&str],
    positions: BTreeMap<String, (i32, i32)>,
    prep: impl FnOnce(&mut crate::harness::Harness),
) -> (crate::harness::Harness, std::path::PathBuf) {
    desktop_on(crate::harness::Harness::new(), name, files, positions, prep)
}

fn desktop_on(
    mut h: crate::harness::Harness,
    name: &str,
    files: &[&str],
    positions: BTreeMap<String, (i32, i32)>,
    prep: impl FnOnce(&mut crate::harness::Harness),
) -> (crate::harness::Harness, std::path::PathBuf) {
    let persisted = crate::state::Persisted {
        desktop_cells: Some(positions),
        desktop_cells_from: Some(crate::state::positions_stamp(&BTreeMap::new())),
        ..Default::default()
    };
    h.output("TEST-1", 1024, 768);
    prep(&mut h);
    let desk = crate::harness::scratch().join(name);
    let _ = std::fs::remove_dir_all(&desk);
    std::fs::create_dir_all(&desk).unwrap();
    for f in files {
        std::fs::write(desk.join(f), "").unwrap();
    }
    create(&mut h.state, desk.clone(), persisted, None);
    h.state.rescan_desktop();
    settle_area(&mut h);
    (h, desk)
}

/// Lays the desktop out as if its area had held long enough for new icons to pin their cells.
fn settle_area(h: &mut crate::harness::Harness) {
    if let Some(view) = h.state.desktop.as_mut() {
        view.area_changed = None;
    }
    h.state.relayout_desktop();
}

fn icon(h: &crate::harness::Harness, name: &str) -> usize {
    let view = h.state.desktop.as_ref().unwrap();
    view.entries.iter().position(|e| e.name == name).unwrap()
}

#[test]
fn a_file_arriving_from_outside_takes_the_next_free_cell_and_moves_no_icon() {
    let (mut h, desk) = desktop_in("desktop-arrivals", &["later.txt", "todo.txt"]);
    let cell = |h: &crate::harness::Harness, name: &str| {
        h.state.desktop.as_ref().unwrap().cells[icon(h, name)]
    };
    let (later, todo) = (cell(&h, "later.txt"), cell(&h, "todo.txt"));
    std::fs::write(desk.join("fresh.txt"), "").unwrap();
    std::fs::write(desk.join("Shortcut to plans.txt"), "").unwrap();
    h.state.rescan_desktop();
    assert_eq!(cell(&h, "later.txt"), later);
    assert_eq!(cell(&h, "todo.txt"), todo);
    let view = h.state.desktop.as_ref().unwrap();
    let taken: HashSet<_> = view.cells.iter().map(|r| (r.x, r.y)).collect();
    assert_eq!(
        taken.len(),
        view.entries.len(),
        "every icon has a cell of its own"
    );
    let next = |r: Rect| r.y > todo.y || r.x > todo.x;
    assert!(next(cell(&h, "fresh.txt")) && next(cell(&h, "Shortcut to plans.txt")));

    h.state.arrange_by(desktop::ArrangeBy::Name);
    let v = h.state.desktop.as_ref().unwrap();
    let mut by_cell: Vec<_> = v.entries.iter().zip(&v.cells).collect();
    by_cell.sort_by_key(|(_, r)| (r.x, r.y));
    let shown: Vec<_> = by_cell.into_iter().map(|(e, _)| &e.name).collect();
    let listed: Vec<_> = v.entries.iter().map(|e| &e.name).collect();
    assert_eq!(
        shown, listed,
        "Arrange Icons By Name lays them out in name order"
    );
}

/// The file names of the icons down the columns, left to right.
fn shown_order(h: &crate::harness::Harness) -> Vec<String> {
    let v = h.state.desktop.as_ref().unwrap();
    let order = desktop::free_order(&v.cells);
    (order.into_iter())
        .map(|i| &v.entries[i])
        .filter(|e| e.kind == desktop::Kind::File)
        .map(|e| e.name.clone())
        .collect()
}

#[test]
fn arrange_by_size_type_and_modified_lays_the_files_out_in_that_order_and_saves_their_cells() {
    let (mut h, desk) = desktop_in("desktop-arrange-by", &[]);
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    for (name, bytes, age) in [
        ("a.zip", 30, 2),
        ("b.txt", 10, 0),
        ("c.txt", 20, 3),
        ("d.png", 5, 1),
    ] {
        let f = std::fs::File::create(desk.join(name)).unwrap();
        f.set_len(bytes).unwrap();
        f.set_modified(old + std::time::Duration::from_secs(age * 100))
            .unwrap();
    }
    std::fs::create_dir(desk.join("e")).unwrap();
    h.state.rescan_desktop();
    assert_eq!(shown_order(&h), ["e", "a.zip", "b.txt", "c.txt", "d.png"]);

    use desktop::ArrangeBy;
    h.state.arrange_by(ArrangeBy::Size);
    assert_eq!(
        shown_order(&h),
        ["e", "d.png", "b.txt", "c.txt", "a.zip"],
        "the folder first, then the files smallest first"
    );
    h.state.arrange_by(ArrangeBy::Modified);
    assert_eq!(shown_order(&h), ["e", "b.txt", "d.png", "a.zip", "c.txt"]);
    h.state.arrange_by(ArrangeBy::Type);
    let order = shown_order(&h);
    assert_eq!(order[0], "e");
    assert!(
        order.windows(2).any(|w| w == ["b.txt", "c.txt"]),
        "the two text documents side by side: {order:?}"
    );
    let v = h.state.desktop.as_ref().unwrap();
    let grid = h.state.desktop_grid();
    let area = h.state.desktop_area();
    for (e, r) in v.entries.iter().zip(&v.cells) {
        assert_eq!(
            v.positions.get(e.cell_key().as_ref()),
            Some(&desktop::cell_at(grid, area, r.x, r.y)),
            "{} keeps its arranged cell",
            e.name
        );
    }
    assert_eq!(v.sort, ArrangeBy::Type);

    h.state.desktop_command(DesktopCommand::AutoArrange, None);
    h.state.arrange_by(ArrangeBy::Size);
    std::fs::write(desk.join("f.txt"), "fifteen bytes..").unwrap();
    h.state.rescan_desktop();
    assert_eq!(
        shown_order(&h),
        ["e", "d.png", "b.txt", "f.txt", "c.txt", "a.zip"],
        "under Auto Arrange a new file flows into its sorted place"
    );
}

#[test]
fn the_arrange_menu_pins_in_every_look_at_scale_1_and_2() {
    let (items, _) = arrange_menu(true, desktop::ArrangeBy::Modified);
    pin_menus(&[("arrange", items)], "tests/pins/arrange_menu.txt");
}

/// Draws each of `menus` in every look at scale 1 and 2, with the second row lit, and checks the
/// hashes against the pin file `pins` in the crate.
fn pin_menus(menus: &[(&str, Vec<MenuItem>)], pins: &str) {
    use reprisekit::controls::menu::{MenuStyle, draw_menu};
    use reprisekit::interface::Interface;
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = reprisekit::interfaces::theme_for(interface);
        let text = reprisekit::text::TextRenderer::load(&base.fonts);
        for (name, items) in menus {
            let room = (i32::MAX, i32::MAX);
            let layout = MenuStyle::context_for(&base, items).layout_within(
                &text,
                items,
                base.fonts.size_px,
                room,
            );
            for s in [1, 2] {
                let l = layout.scaled(s);
                let mut c = reprisekit::raster::Canvas::new(l.width as u32, l.height as u32);
                let (theme, text) = (base.scaled(s), text.for_output(s));
                draw_menu(&mut c, &theme, text, &l, items, Some(1), "", true);
                got.push((
                    format!("{interface:?} {name} {s}"),
                    reprisekit::pins::fnv(&c),
                ));
            }
        }
    }
    reprisekit::pins::check_file(&reprisekit::crate_dir!().join(pins), &got);
}

#[test]
fn a_place_and_a_file_of_its_name_each_keep_a_saved_cell_of_their_own() {
    let documents = desktop::place("documents").unwrap();
    let folder = file("Documents");
    let bin = desktop::recycle_bin(PathBuf::from("/t/files"), true);
    assert_eq!(
        documents.name, folder.name,
        "the place's name is the folder's"
    );
    let entries = [documents.clone(), bin, folder.clone(), file("Recycle Bin")];
    let old = || {
        BTreeMap::from([
            ("Documents".to_string(), (2, 2)),
            ("Recycle Bin".to_string(), (3, 3)),
        ])
    };
    let none = |_: &str| false;
    let mut positions = old();
    assert!(migrate_system_keys(none, &mut positions));
    assert_eq!(
        positions,
        BTreeMap::from([
            ("/documents".to_string(), (2, 2)),
            ("/recycle-bin".to_string(), (3, 3)),
        ]),
        "the places keep the cells they held"
    );
    positions.insert("Documents".into(), (1, 1));
    let mut overflowed = positions.clone();
    overflowed.remove("/documents");
    assert!(
        !migrate_system_keys(none, &mut overflowed),
        "once: a place without a saved cell takes no file's"
    );
    assert_eq!(overflowed.get("Documents"), Some(&(1, 1)));
    let mut held = old();
    assert!(migrate_system_keys(|n| n == "Documents", &mut held));
    assert_eq!(
        held,
        BTreeMap::from([
            ("Documents".to_string(), (2, 2)),
            ("/recycle-bin".to_string(), (3, 3)),
        ]),
        "a file in the folder keeps the cell of its name"
    );
    let mut unlisted = BTreeMap::from([
        ("Computer".to_string(), (1, 1)),
        (reprisefs::places::home_label(), (2, 2)),
    ]);
    assert!(migrate_system_keys(none, &mut unlisted));
    assert_eq!(
        unlisted,
        BTreeMap::from([
            ("/computer".to_string(), (1, 1)),
            ("/home".to_string(), (2, 2))
        ]),
        "system icons turned off move too"
    );

    let area = Rect::new(0, 0, 800, 600);
    let grid = desktop::Cell::square(desktop::CELL);
    let keys: Vec<_> = entries.iter().map(|e| e.cell_key()).collect();
    let names: Vec<&str> = keys.iter().map(|k| k.as_ref()).collect();
    let cells = desktop::layout_free(grid, area, &names, &positions, &HashSet::new());
    let at = |c: (i32, i32)| desktop::cell_rect(grid, area, c.0, c.1);
    assert_eq!(cells[0], at((2, 2)));
    assert_eq!(cells[1], at((3, 3)));
    assert_eq!(cells[2], at((1, 1)));
    let held: HashSet<_> = cells.iter().map(|r| (r.x, r.y)).collect();
    assert_eq!(held.len(), 4, "four icons, four cells");
}

fn listed_on(s: &State, name: &str) -> bool {
    (s.desktop.as_ref().unwrap().entries.iter()).any(|e| e.name == name)
}

fn cell_of(h: &crate::harness::Harness, name: &str) -> Rect {
    h.state.desktop.as_ref().unwrap().cells[icon(h, name)]
}

#[test]
fn a_file_named_like_a_system_icon_deleted_with_none_shown_parks_its_cell() {
    let saved = BTreeMap::from([
        ("Documents".to_string(), (3, 3)),
        ("a.txt".to_string(), (0, 0)),
    ]);
    let files = ["Documents", "a.txt"];
    let (mut h, desk) = desktop_saved_with("desktop-system-name", &files, saved, |h| {
        h.state.config.system_icons.clear()
    });
    let placed = cell_of(&h, "Documents");
    std::fs::remove_file(desk.join("Documents")).unwrap();
    h.state.rescan_desktop();
    h.until("Documents gone", |s| !listed_on(s, "Documents"));
    let view = h.state.desktop.as_ref().unwrap();
    assert!(
        !view.positions.keys().any(|k| k.starts_with('/')),
        "no system key takes the cell"
    );
    assert_eq!(view.parked.get("Documents"), Some(&(3, 3)));
    std::fs::write(desk.join("Documents"), "").unwrap();
    h.state.rescan_desktop();
    h.until("Documents back", |s| listed_on(s, "Documents"));
    assert_eq!(cell_of(&h, "Documents"), placed, "Undo puts it back");
}

#[test]
fn a_new_full_name_renames_the_home_icon_where_it_stands() {
    let saved = BTreeMap::from([("/home".to_string(), (3, 3))]);
    let (mut h, _) = desktop_saved_with("desktop-renamed-user", &[], saved, |h| {
        h.state.config.system_icons = vec!["home".into()]
    });
    let home = reprisefs::places::home_label();
    let shown = |s: &State| s.desktop.as_ref().unwrap().entries[0].label.clone();
    h.until("the home icon", |s| {
        !s.desktop.as_ref().unwrap().entries.is_empty()
    });
    assert_eq!(shown(&h.state), home);
    let placed = h.state.desktop.as_ref().unwrap().cells[0];
    let was = &mut h.state.desktop.as_mut().unwrap().entries[0];
    (was.name, was.label) = ("Rosa's Home".into(), "Rosa's Home".into());
    h.state.show_user_name();
    h.until("the new name", |s| shown(s) == home);
    assert_eq!(h.state.desktop.as_ref().unwrap().cells[0], placed);
}

#[test]
fn a_placed_icon_deleted_and_brought_back_returns_to_its_cell() {
    let (mut h, desk) = desktop_in("desktop-gone-back", &["a.txt", "b.txt"]);
    h.state.place_icon("b.txt", (3, 3).into());
    let placed = cell_of(&h, "b.txt");
    std::fs::remove_file(desk.join("b.txt")).unwrap();
    h.state.rescan_desktop();
    h.until("b.txt gone", |s| !listed_on(s, "b.txt"));
    let view = h.state.desktop.as_ref().unwrap();
    assert!(
        !view.positions.contains_key("b.txt"),
        "not saved while gone"
    );
    assert!(view.parked.contains_key("b.txt"));
    std::fs::write(desk.join("b.txt"), "").unwrap();
    h.state.rescan_desktop();
    h.until("b.txt back", |s| listed_on(s, "b.txt"));
    assert_eq!(
        cell_of(&h, "b.txt"),
        placed,
        "Undo puts it back where it was"
    );
    assert!(
        h.state
            .desktop
            .as_ref()
            .unwrap()
            .positions
            .contains_key("b.txt")
    );
}

#[test]
fn ctrl_v_on_the_desktop_leaves_an_icon_cut_from_it_in_its_cell() {
    let (mut h, desk) = desktop_in("desktop-cut-paste-here", &["a.txt", "b.txt"]);
    h.state.place_icon("b.txt", (3, 3).into());
    let placed = cell_of(&h, "b.txt");
    h.state.copy_icons(icon(&h, "b.txt"), true);
    assert!(h.state.own_file_clip().is_some_and(|c| c.cut));
    h.state.paste_on_desktop();
    h.until("the cut is used up", |s| s.own_file_clip().is_none());
    assert_eq!(cell_of(&h, "b.txt"), placed);
    assert!(desk.join("b.txt").exists());
}

#[test]
fn a_file_saved_by_rename_and_replace_keeps_its_cell() {
    let (mut h, desk) = desktop_in("desktop-save-replace", &["a.txt", "b.txt"]);
    h.state.place_icon("b.txt", (3, 3).into());
    let placed = cell_of(&h, "b.txt");
    std::fs::rename(desk.join("b.txt"), desk.join("b.txt.bak")).unwrap();
    h.state.rescan_desktop();
    h.until("b.txt gone", |s| !listed_on(s, "b.txt"));
    std::fs::write(desk.join("b.txt"), "saved").unwrap();
    h.state.rescan_desktop();
    h.until("b.txt back", |s| listed_on(s, "b.txt"));
    assert_eq!(cell_of(&h, "b.txt"), placed);
    assert_ne!(cell_of(&h, "b.txt.bak"), placed);
}

#[test]
fn a_file_missing_at_the_first_scan_parks_its_cell_and_the_next_session_drops_it() {
    let positions = BTreeMap::from([
        ("a.txt".to_string(), (2, 2)),
        ("gone.txt".to_string(), (3, 3)),
        ("/computer".to_string(), (4, 4)),
    ]);
    let (mut h, desk) = desktop_saved("desktop-gone-session", &["a.txt"], positions);
    let view = h.state.desktop.as_ref().unwrap();
    assert!(
        !view.positions.contains_key("gone.txt"),
        "not saved while gone"
    );
    assert_eq!(view.positions.get("a.txt"), Some(&(2, 2)));
    assert_eq!(
        view.positions.get("/computer"),
        Some(&(4, 4)),
        "system keys stay"
    );
    let gone = desktop::cell_rect(h.state.desktop_grid(), h.state.desktop_area(), 3, 3);
    std::fs::write(desk.join("gone.txt"), "").unwrap();
    h.state.rescan_desktop();
    h.until("gone.txt listed", |s| listed_on(s, "gone.txt"));
    assert_eq!(cell_of(&h, "gone.txt"), gone, "back within the session");

    std::fs::remove_file(desk.join("gone.txt")).unwrap();
    h.state.rescan_desktop();
    h.until("gone.txt gone", |s| !listed_on(s, "gone.txt"));
    let saved = h.state.desktop.as_ref().unwrap().positions.clone();
    drop(h);
    let (mut h, desk) = desktop_saved("desktop-gone-session", &["a.txt"], saved);
    std::fs::write(desk.join("gone.txt"), "").unwrap();
    h.state.rescan_desktop();
    h.until("gone.txt listed", |s| listed_on(s, "gone.txt"));
    assert_ne!(
        cell_of(&h, "gone.txt"),
        gone,
        "the next session gives it the next free cell"
    );
}

#[test]
fn a_listing_holding_none_of_the_saved_files_keeps_their_cells() {
    let positions = BTreeMap::from([("a.txt".to_string(), (2, 2))]);
    let (mut h, desk) = desktop_saved("desktop-late-mount", &[], positions);
    let view = h.state.desktop.as_ref().unwrap();
    assert_eq!(
        view.positions.get("a.txt"),
        Some(&(2, 2)),
        "an empty mountpoint"
    );
    let placed = desktop::cell_rect(h.state.desktop_grid(), h.state.desktop_area(), 2, 2);
    std::fs::write(desk.join("a.txt"), "").unwrap();
    h.state.rescan_desktop();
    h.until("a.txt listed", |s| listed_on(s, "a.txt"));
    assert_eq!(cell_of(&h, "a.txt"), placed, "the drive mounted");
}

/// A desktop whose folder `name` does not exist yet, with the saved cells `positions`.
fn desktop_unread(
    name: &str,
    positions: BTreeMap<String, (i32, i32)>,
) -> (crate::harness::Harness, std::path::PathBuf) {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let desk = crate::harness::scratch().join(name);
    let _ = std::fs::remove_dir_all(&desk);
    let persisted = crate::state::Persisted {
        desktop_cells: Some(positions),
        desktop_cells_from: Some(crate::state::positions_stamp(&BTreeMap::new())),
        ..Default::default()
    };
    create(&mut h.state, desk.clone(), persisted, None);
    h.state.rescan_desktop();
    (h, desk)
}

#[test]
fn a_listing_that_fails_drops_no_saved_cell() {
    let positions = BTreeMap::from([
        ("a.txt".to_string(), (2, 2)),
        ("gone.txt".to_string(), (3, 3)),
    ]);
    let (mut h, desk) = desktop_unread("desktop-unlisted", positions);
    let saved = |h: &crate::harness::Harness, n: &str| {
        (h.state.desktop.as_ref().unwrap().positions).contains_key(n)
    };
    assert!(saved(&h, "gone.txt"), "an unreadable folder drops nothing");
    std::fs::create_dir(&desk).unwrap();
    std::fs::write(desk.join("a.txt"), "").unwrap();
    h.state.rescan_desktop();
    assert!(!saved(&h, "gone.txt"), "a whole listing drops it");
    assert!(saved(&h, "a.txt"));
}

#[test]
fn a_first_scan_without_the_folder_moves_an_old_system_key() {
    let positions = BTreeMap::from([("Recycle Bin".to_string(), (3, 3))]);
    let (h, _) = desktop_unread("desktop-unlisted-bin", positions);
    let view = h.state.desktop.as_ref().unwrap();
    assert_eq!(view.positions.get("/recycle-bin"), Some(&(3, 3)));
    let at = desktop::cell_rect(h.state.desktop_grid(), h.state.desktop_area(), 3, 3);
    assert_eq!(cell_of(&h, "Recycle Bin"), at);
}

#[test]
fn a_parked_cell_another_icon_took_on_its_output_is_not_given_back() {
    let names = |n: &[&str]| n.iter().map(|n| n.to_string()).collect::<HashSet<_>>();
    let one = MonitorId::from("Reprise|Test|1");
    let two = MonitorId::from("Reprise|Test|2");
    let mut positions = BTreeMap::from([
        ("a".to_string(), (1, 1)),
        ("b".to_string(), (2, 2)),
        ("d".to_string(), (3, 3)),
    ]);
    let mut screens = BTreeMap::from([("d".to_string(), two.clone())]);
    let (mut parked, mut parked_screens) = (HashMap::new(), HashMap::new());
    let mut keep = |present: &[&str], positions: &mut BTreeMap<_, _>| {
        keep_cells(
            &names(present),
            Some(&one),
            |a, b| a == b,
            positions,
            &mut screens,
            &mut parked,
            &mut parked_screens,
        )
    };
    assert!(keep(&["a"], &mut positions));
    assert_eq!(positions.len(), 1, "b and d are parked");
    positions.insert("c".into(), (2, 2));
    positions.insert("e".into(), (3, 3));
    keep(&["a", "b", "c", "d", "e"], &mut positions);
    assert_eq!(positions.get("b"), None, "b flows to the next free cell");
    assert_eq!(
        positions.get("d"),
        Some(&(3, 3)),
        "e holds (3, 3) on the primary, d's is TEST-2's"
    );
    assert!(parked.is_empty());
    assert_eq!(screens.get("d"), Some(&two));
}

#[test]
fn a_delete_leaves_its_undo_entry_to_the_explorer_job_that_runs_it() {
    crate::spawn::record();
    let (mut h, _) = desktop_in("desktop-undo-delete", &["report.pdf"]);
    h.state
        .desktop_command(DesktopCommand::NewTextDocument, None);
    h.state.cancel_rename();
    h.state.trash_selection(icon(&h, "report.pdf"));
    assert_eq!(
        h.state.desktop.as_ref().unwrap().undos.label(),
        Some(reprisefs::undo::Label::New)
    );
}

#[test]
fn ctrl_z_does_not_reach_past_a_launcher_rename() {
    let (mut h, desk) = desktop_in("desktop-undo-barrier", &[]);
    let link = desk.join("site.desktop");
    std::fs::write(
        &link,
        "[Desktop Entry]\nType=Link\nName=Site\nURL=https://example.com/\n",
    )
    .unwrap();
    h.state.rescan_desktop();
    h.state.desktop_command(DesktopCommand::NewFolder, None);
    h.state.cancel_rename();
    h.state.begin_rename(icon(&h, "site.desktop"));
    let view = h.state.desktop.as_mut().unwrap();
    view.rename.as_mut().unwrap().1.set_text("Tool");
    h.state.commit_rename();
    ctrl_z(&mut h);
    assert!(
        desk.join("New Folder").is_dir(),
        "nor past a launcher's rename"
    );
}

#[test]
fn ctrl_z_refuses_a_different_file_that_took_the_new_ones_name() {
    let (mut h, desk) = desktop_in("desktop-undo-identity", &[]);
    let new = desk.join("New Text Document.txt");
    h.state
        .desktop_command(DesktopCommand::NewTextDocument, None);
    h.state.cancel_rename();
    std::fs::rename(&new, desk.join("notes.txt")).unwrap();
    std::fs::write(&new, "saved by another program").unwrap();
    ctrl_z(&mut h);
    assert_eq!(
        std::fs::read_to_string(&new).unwrap(),
        "saved by another program"
    );
    assert_eq!(h.state.dialogs.views.len(), 1, "an error box says why");
    assert_eq!(h.state.desktop.as_ref().unwrap().undos.label(), None);
}

#[test]
fn ctrl_z_leaves_a_different_file_that_took_the_renamed_ones_name() {
    let (mut h, desk) = desktop_in("desktop-undo-rename-identity", &["a.txt"]);
    h.state.begin_rename(icon(&h, "a.txt"));
    let view = h.state.desktop.as_mut().unwrap();
    view.rename.as_mut().unwrap().1.set_text("b.txt");
    h.state.commit_rename();
    let b = desk.join("b.txt");
    assert!(b.exists(), "renamed");
    std::fs::rename(&b, desk.join("c.txt")).unwrap();
    std::fs::write(&b, "saved by another program").unwrap();
    ctrl_z(&mut h);
    assert!(!desk.join("a.txt").exists(), "nothing took the old name");
    assert_eq!(
        std::fs::read_to_string(&b).unwrap(),
        "saved by another program"
    );
    assert_eq!(h.state.dialogs.views.len(), 1, "an error box says why");
    assert_eq!(h.state.desktop.as_ref().unwrap().undos.label(), None);
}

/// New Folder at (300, 200) renamed to Plans: the rename's thread has pushed its entry, and no loop
/// turn has landed it.
fn plans_renamed_unlanded(name: &str) -> (crate::harness::Harness, std::path::PathBuf) {
    let (mut h, desk) = desktop_in(name, &[]);
    crate::fsjobs::setup(&mut h.state);
    let view = h.state.desktop.as_mut().unwrap();
    view.auto_arrange = false;
    h.state.desktop_command(DesktopCommand::NewFolder, None);
    h.until("the new folder's rename", |s| {
        s.desktop.as_ref().is_some_and(|v| v.rename.is_some())
    });
    let view = h.state.desktop.as_mut().unwrap();
    view.positions.insert("New Folder".into(), (300, 200));
    view.rename.as_mut().unwrap().1.set_text("Plans");
    h.state.commit_rename();
    let pushed = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.state.desktop.as_ref().unwrap().undos.label() != Some(reprisefs::undo::Label::Rename) {
        assert!(std::time::Instant::now() < pushed, "the rename's entry");
        std::thread::yield_now();
    }
    assert_eq!(h.state.desktop.as_ref().unwrap().renaming, 1);
    (h, desk)
}

#[test]
fn a_second_ctrl_z_waits_for_the_first_and_undo_rename_keeps_the_cell() {
    let (mut h, desk) = plans_renamed_unlanded("desktop-undo-serial");
    h.until("the rename", |s| s.desktop.as_ref().unwrap().renaming == 0);
    let undone = |s: &crate::compositor::State| !s.desktop.as_ref().unwrap().undoing;

    // Two presses with no loop turn between them: the second finds the first still running.
    h.state.undo_icons_head();
    assert!(!undone(&h.state));
    h.state.undo_icons_head();
    h.until("the undo", undone);
    assert!(desk.join("New Folder").is_dir(), "only the rename undone");
    let view = h.state.desktop.as_ref().unwrap();
    assert_eq!(view.undos.label(), Some(reprisefs::undo::Label::New));
    assert_eq!(view.positions.get("New Folder"), Some(&(300, 200)));
    ctrl_z(&mut h);
    h.until("the second undo", undone);
    assert!(!desk.join("New Folder").exists());
}

#[test]
fn ctrl_z_while_a_rename_lands_runs_once_it_landed_and_keeps_the_cell() {
    let (mut h, desk) = plans_renamed_unlanded("desktop-undo-queued");
    h.state.undo_icons_head();
    let view = h.state.desktop.as_ref().unwrap();
    assert!(!view.undoing, "the undo waits for the rename");
    assert!(view.queued_undo.is_some());
    h.until("the undo", |s| {
        let v = s.desktop.as_ref().unwrap();
        v.renaming == 0 && !v.undoing && v.undos.label() == Some(reprisefs::undo::Label::New)
    });
    assert!(desk.join("New Folder").is_dir());
    assert!(!desk.join("Plans").exists());
    let view = h.state.desktop.as_ref().unwrap();
    assert_eq!(view.positions.get("New Folder"), Some(&(300, 200)));
    assert_eq!(view.queued_undo, None);
}

#[test]
fn the_desktop_menu_opened_while_a_rename_lands_offers_undo() {
    let (mut h, _) = plans_renamed_unlanded("desktop-undo-menu");
    h.state.open_desktop_menu((600, 400));
    let undo = h.state.menus[0].items.iter().find_map(|item| match item {
        MenuItem::Entry { label, enabled, .. } if label == "Undo Rename" => Some(*enabled),
        _ => None,
    });
    assert_eq!(undo, Some(true));
    h.state.close_menu();
    h.until("the rename", |s| s.desktop.as_ref().unwrap().renaming == 0);
}

#[test]
fn the_undo_rows_click_takes_only_the_entry_it_named() {
    use reprisefs::undo::{Undoable, file_id};
    let (mut h, desk) = desktop_in("desktop-undo-named", &[]);
    crate::fsjobs::setup(&mut h.state);
    h.state.desktop_command(DesktopCommand::NewFolder, None);
    h.until("the new folder's rename", |s| {
        s.desktop.as_ref().is_some_and(|v| v.rename.is_some())
    });
    h.state.cancel_rename();
    let later = desk.join("later.txt");
    std::fs::write(&later, "1").unwrap();
    let undos = &h.state.desktop.as_ref().unwrap().undos;
    let (named, _) = undos.head().expect("Undo New");
    undos.push(Undoable::New(later.clone(), file_id(&later)));
    let undone = |s: &crate::compositor::State| !s.desktop.as_ref().unwrap().undoing;

    h.state.desktop_command(DesktopCommand::Undo(named), None);
    h.until("the undo", undone);
    assert!(
        desk.join("New Folder").is_dir() && later.exists(),
        "no longer on top"
    );
    let (top, _) = h.state.desktop.as_ref().unwrap().undos.head().unwrap();
    h.state.desktop_command(DesktopCommand::Undo(top), None);
    h.until("the undo", undone);
    assert!(desk.join("New Folder").is_dir() && !later.exists());
}

#[test]
fn undo_is_greyed_with_nothing_to_undo() {
    let (items, commands) = desktop_menu(Pastable::Nothing, true, None, false);
    assert!(matches!(
        &items[7],
        MenuItem::Entry { label, enabled: false, shortcut: Some(keys), .. }
            if label == "Undo" && keys == "Ctrl+Z"
    ));
    assert_eq!(commands[7], None);
}

#[test]
fn the_desktop_menu_pins_in_every_look_at_scale_1_and_2() {
    let entry = "1:1".parse().unwrap();
    let menus = [
        ("nothing to undo", None),
        ("undo new", Some((entry, reprisefs::undo::Label::New, true))),
    ]
    .map(|(name, undo)| (name, desktop_menu(Pastable::Nothing, true, undo, false).0));
    pin_menus(&menus, "tests/pins/desktop_menu.txt");
}

#[test]
fn undo_is_greyed_and_ctrl_z_inert_while_the_files_are_off_or_an_undo_runs() {
    for (show_files, live) in [(false, true), (true, false)] {
        let entry = "1:1".parse().unwrap();
        let undo = Some((entry, reprisefs::undo::Label::New, live));
        let (items, commands) = desktop_menu(Pastable::Nothing, show_files, undo, false);
        assert!(matches!(items[7], MenuItem::Entry { enabled: false, .. }));
        assert_eq!(commands[7], None);
    }
    let (mut h, desk) = desktop_in("desktop-undo-hidden", &[]);
    h.state.desktop_command(DesktopCommand::NewFolder, None);
    h.state.cancel_rename();
    h.state.config.desktop_icons = false;
    ctrl_z(&mut h);
    assert!(desk.join("New Folder").is_dir());
    assert_eq!(
        h.state.desktop.as_ref().unwrap().undos.label(),
        Some(reprisefs::undo::Label::New)
    );
}

/// A New Text Document grown past the whole drive's size, so its Recycle Bin refuses it.
fn new_document_too_big_for_its_bin(h: &mut crate::harness::Harness, desk: &Path) -> PathBuf {
    h.state
        .desktop_command(DesktopCommand::NewTextDocument, None);
    h.state.cancel_rename();
    let doc = desk.join("New Text Document.txt");
    let size = reprisefs::bincap::drive_size(desk);
    let file = std::fs::OpenOptions::new().write(true).open(&doc).unwrap();
    file.set_len(size + 1).unwrap();
    doc
}

/// The entry the open erase question's Yes undoes.
fn erase_question(h: &crate::harness::Harness) -> reprisefs::undo::EntryId {
    let d = &h.state.dialogs.views.last().expect("the question").dialog;
    assert_eq!(d.title, "Confirm File Delete");
    match d.answers()[0] {
        crate::dialog::Outcome::UndoErase(entry) => entry,
        ref other => panic!("Yes is {other:?}"),
    }
}

#[test]
fn ctrl_z_asks_before_erasing_what_the_bin_refuses_and_yes_erases_only_that_item() {
    let (mut h, desk) = desktop_in("desktop-undo-refused", &[]);
    h.state.desktop_command(DesktopCommand::NewFolder, None);
    h.state.cancel_rename();
    let doc = new_document_too_big_for_its_bin(&mut h, &desk);
    ctrl_z(&mut h);
    assert!(doc.exists(), "nothing erased unasked");
    let entry = erase_question(&h);
    h.state
        .apply_dialog(crate::dialog::Outcome::UndoErase(entry));
    assert!(!doc.exists());
    assert!(desk.join("New Folder").is_dir());
    assert_eq!(
        h.state.desktop.as_ref().unwrap().undos.label(),
        Some(reprisefs::undo::Label::New)
    );
}

#[test]
fn the_erase_answer_leaves_a_new_item_made_at_the_same_name_while_it_was_open() {
    let (mut h, desk) = desktop_in("desktop-undo-erase", &[]);
    let doc = new_document_too_big_for_its_bin(&mut h, &desk);
    ctrl_z(&mut h);
    let entry = erase_question(&h);
    std::fs::remove_file(&doc).unwrap();
    h.state
        .desktop_command(DesktopCommand::NewTextDocument, None);
    h.state.cancel_rename();
    std::fs::write(&doc, "typed since").unwrap();
    h.state
        .apply_dialog(crate::dialog::Outcome::UndoErase(entry));
    assert_eq!(std::fs::read_to_string(&doc).unwrap(), "typed since");
    assert_eq!(
        h.state.desktop.as_ref().unwrap().undos.label(),
        Some(reprisefs::undo::Label::New)
    );
}

#[test]
fn ctrl_z_works_again_after_an_undo_fails_to_start_or_gives_up() {
    let (mut h, _desk) = desktop_in("desktop-undo-ended", &[]);
    crate::fsjobs::setup(&mut h.state);
    for cmd in [DesktopCommand::NewFolder, DesktopCommand::NewTextDocument] {
        h.state.desktop_command(cmd, None);
        h.until("the new item's rename", |s| {
            s.desktop.as_ref().is_some_and(|v| v.rename.is_some())
        });
        h.state.cancel_rename();
    }
    h.state.fsjobs.deadline = Some(std::time::Duration::from_millis(50));
    let undoing = |s: &crate::compositor::State| s.desktop.as_ref().unwrap().undoing;

    h.state.fsjobs.refuse_threads = true;
    h.state.undo_icons_head();
    assert!(!undoing(&h.state), "no thread started");
    h.state.fsjobs.refuse_threads = false;

    h.state.fsjobs.hold_action_threads();
    h.state.undo_icons_head();
    assert!(undoing(&h.state));
    h.until("the give-up", |s| !undoing(s));
    let d = &h.state.dialogs.views.last().expect("an error box").dialog;
    assert_eq!(d.title, "Undo");
    assert_eq!(
        h.state.desktop.as_ref().unwrap().undos.label(),
        Some(reprisefs::undo::Label::New),
        "an undo that gave up before it began took nothing"
    );
}

#[test]
fn undo_stays_greyed_until_an_undo_that_gave_up_while_changing_lands() {
    let (mut h, desk) = desktop_in("desktop-undo-late", &[]);
    let runtime = crate::harness::scratch().join("desktop-undo-late-runtime");
    let _ = std::fs::remove_dir_all(&runtime);
    std::fs::create_dir_all(&runtime).unwrap();
    let history = runtime.join("reprise-undo");
    h.state.desktop.as_mut().unwrap().undos = reprisefs::undo::SharedUndo::at(history.clone());
    h.state.desktop_command(DesktopCommand::NewFolder, None);
    h.state.cancel_rename();
    let undoing = |s: &crate::compositor::State| s.desktop.as_ref().unwrap().undoing;
    crate::fsjobs::setup(&mut h.state);
    h.state.fsjobs.deadline = Some(std::time::Duration::from_millis(50));
    let lock = std::fs::File::create(runtime.join("reprise-undo.lock")).unwrap();
    lock.lock().unwrap();

    h.state.undo_icons_head();
    h.until("the give-up", |s| !s.dialogs.views.is_empty());
    let text = &h.state.dialogs.views.last().unwrap().dialog.text;
    // A loaded machine may start the work past the deadline, which then changes nothing.
    let changing = text.contains("may still be made");
    assert_eq!(undoing(&h.state), changing, "{text}");
    h.until("the work lands", |s| !undoing(s));
    drop(lock);

    assert!(
        desk.join("New Folder").is_dir(),
        "the lock kept the undo out"
    );
    assert_eq!(
        h.state.desktop.as_ref().unwrap().undos.label(),
        Some(reprisefs::undo::Label::New)
    );
}

#[test]
fn while_pictures_rotate_ctrl_z_says_so_and_the_undo_row_greys() {
    let (mut h, desk) = desktop_in("desktop-undo-rotate", &[]);
    let runtime = crate::harness::scratch().join("desktop-undo-rotate-runtime");
    let _ = std::fs::remove_dir_all(&runtime);
    std::fs::create_dir_all(&runtime).unwrap();
    let history = reprisefs::undo::SharedUndo::at(runtime.join("reprise-undo"));
    h.state.desktop.as_mut().unwrap().undos = history.clone();
    h.state.desktop_command(DesktopCommand::NewFolder, None);
    h.state.cancel_rename();
    let offers_undo = |h: &mut crate::harness::Harness| {
        h.state.open_desktop_menu((300, 300));
        let crate::menuview::MenuKind::Desktop { commands, .. } = &h.state.menus[0].kind else {
            panic!("the desktop's menu");
        };
        let offers = (commands.iter()).any(|c| matches!(c, Some(DesktopCommand::Undo(_))));
        h.state.close_menu();
        offers
    };
    let turning = history.hold_for_rotate().expect("held");
    assert!(!offers_undo(&mut h));
    ctrl_z(&mut h);
    let text = &h.state.dialogs.views.last().expect("a box").dialog.text;
    assert_eq!(text, "Pictures are still being rotated.");
    assert!(desk.join("New Folder").is_dir());
    drop(turning);
    assert!(offers_undo(&mut h));
}

#[test]
fn ctrl_z_hands_an_entry_that_is_more_than_a_desktop_new_or_rename_to_explorer() {
    let (mut h, desk) = desktop_in("desktop-undo-explorer", &["x.txt"]);
    let from = desk.parent().unwrap().join("elsewhere-x.txt");
    let view = h.state.desktop.as_mut().unwrap();
    view.undos.push(reprisefs::undo::Undoable::Move {
        from,
        to: desk.join("x.txt"),
        listed: false,
        id: None,
        left: None,
        link: None,
    });
    let entry = view.undos.top(|id, _| id).expect("the move's entry");
    crate::spawn::record();
    ctrl_z(&mut h);
    let job = h.state.filejobs.jobs.last().expect("an Explorer job");
    let entry = entry.to_string();
    assert_eq!(job.args, ["--undo", entry.as_str()]);
    assert!(desk.join("x.txt").exists(), "the desktop moved nothing");
    assert_eq!(
        h.state.desktop.as_ref().unwrap().undos.label(),
        Some(reprisefs::undo::Label::Move),
        "Explorer takes the entry"
    );
}

#[test]
fn hiding_a_system_icon_or_renaming_a_place_leaves_the_undo_history() {
    let (mut h, _desk) = desktop_in("desktop-undo-config", &[]);
    h.state.desktop_command(DesktopCommand::NewFolder, None);
    h.state.cancel_rename();
    let view = h.state.desktop.as_ref().unwrap();
    let place = (view.entries.iter())
        .position(|e| matches!(e.kind, desktop::Kind::Place(_)))
        .expect("a place on the desktop");
    h.state.begin_rename(place);
    let view = h.state.desktop.as_mut().unwrap();
    view.rename.as_mut().unwrap().1.set_text("Mine");
    h.state.commit_rename();
    let shown = h.state.config.system_icons.clone();
    h.state.hide_system_icons(&shown[..1]);
    assert_eq!(
        h.state.desktop.as_ref().unwrap().undos.label(),
        Some(reprisefs::undo::Label::New)
    );
}

#[test]
fn the_new_items_scan_leaves_a_rename_the_user_is_typing() {
    let (mut h, _desk) = desktop_in("desktop-new-typing", &["a.txt", "b.txt"]);
    let a = icon(&h, "a.txt");
    h.state.begin_rename(a);
    let view = h.state.desktop.as_mut().unwrap();
    view.rename.as_mut().unwrap().1.set_text("typed");
    view.made = Some("b.txt".into());
    h.state.rescan_desktop();
    let view = h.state.desktop.as_ref().unwrap();
    let (i, edit) = view.rename.as_ref().unwrap();
    assert_eq!(
        (view.entries[*i].name.as_str(), edit.text()),
        ("a.txt", "typed")
    );
}

#[test]
fn new_lists_the_templates_under_text_document_above_the_zip_and_one_makes_a_copy_in_rename() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let root = crate::harness::scratch().join("desktop-templates");
    let (desk, folder) = (root.join("Desktop"), root.join("Templates"));
    std::fs::create_dir_all(&desk).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Report.odt"), "body").unwrap();
    std::fs::write(folder.join("Notes & Plans.txt"), "").unwrap();
    create(&mut h.state, desk.clone(), Default::default(), None);

    let templates = reprisefs::templates::list(&folder);
    let (items, commands) = new_menu(&templates);
    let labels: Vec<&str> = (items.iter())
        .filter_map(|i| match i {
            MenuItem::Entry { label, .. } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        labels,
        [
            "Folder",
            "Shortcut...",
            "Text Document",
            "Notes & Plans",
            "Report",
            "Compressed (zipped) Folder"
        ]
    );
    let report = folder.join("Report.odt");
    assert_eq!(commands[5], Some(DesktopCommand::NewFrom(report.clone())));

    h.state
        .desktop_command(DesktopCommand::NewFrom(report), None);
    assert_eq!(
        std::fs::read_to_string(desk.join("Report.odt")).unwrap(),
        "body"
    );
    let view = h.state.desktop.as_ref().unwrap();
    let (i, _) = view.rename.as_ref().expect("the copy's rename begins");
    assert_eq!(view.entries[*i].name, "Report.odt");
    assert_eq!(view.undos.label(), Some(reprisefs::undo::Label::New));
}

#[test]
fn recycle_bin_properties_start_explorer_and_open_no_dialog() {
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.desktop_command(DesktopCommand::BinProperties, None);
    assert!(
        h.state.dialogs.views.is_empty(),
        "no dialog of the desktop's own"
    );
    assert_eq!(crate::spawn::recorded(), ["reprise-explorer"]);
}

/// The command line after the program's name of each file job started.
fn job_args(h: &crate::harness::Harness) -> Vec<Vec<String>> {
    (h.state.filejobs.jobs.iter())
        .map(|j| {
            (j.args.iter())
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        })
        .collect()
}

#[test]
fn a_drop_of_files_runs_in_explorer_and_an_icon_put_on_a_cell_lands_there() {
    use crate::dragview::{DragSource, DropOp, DropTarget};
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let desk = crate::harness::scratch().join("desktop-drop-cell");
    std::fs::create_dir_all(&desk).unwrap();
    create(&mut h.state, desk.clone(), Default::default(), None);
    let report = PathBuf::from("/srv/report.txt");
    let none = crate::dragview::Found::default();
    let file = [DragSource::file(report.clone())];
    let folder = DropTarget::Folder(PathBuf::from("/srv/Reports"));
    h.state.put_all(&file, &folder, DropOp::Move, &none);
    h.state.put_all(
        &file,
        &DropTarget::Desktop((3, 2).into()),
        DropOp::Copy,
        &none,
    );
    let d = desk.display().to_string();
    assert_eq!(
        job_args(&h),
        [
            vec!["--put", "move", "/srv/Reports", "--", "/srv/report.txt"],
            vec!["--put", "copy", &d, "--", "/srv/report.txt"],
        ]
    );
    assert!(
        h.state.dialogs.views.is_empty(),
        "Explorer asks, not the desktop"
    );
    h.state.land_job_icons(&["other.txt".into()]);
    let pinned = |h: &crate::harness::Harness, name: &str| {
        (h.state.desktop.as_ref()).and_then(|v| v.positions.get(name).copied())
    };
    assert_eq!(pinned(&h, "other.txt"), None, "only the job's own icon");
    h.state.land_job_icons(&["report.txt".into()]);
    assert_eq!(
        pinned(&h, "report.txt"),
        Some((3, 2)),
        "the copy takes the drop cell"
    );
}

#[test]
fn files_dropped_on_a_zip_icon_go_into_it_in_explorer_and_a_read_only_zip_takes_none() {
    use crate::dragview::{DragSource, DropOp, DropTarget};
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    create(&mut h.state, "/d".into(), Default::default(), None);
    let zip = |name: &str, writes: bool| DesktopEntry {
        zip: Some(crate::desktop::Zip {
            writes,
            locked: false,
        }),
        ..file(name)
    };
    h.state.desktop.as_mut().unwrap().entries = vec![
        zip("box.zip", true),
        zip("shut.zip", false),
        file("a.txt"),
        file("b.txt"),
    ];
    h.state.relayout_desktop();
    let on = |h: &crate::harness::Harness, i: usize| {
        let c = h.state.desktop.as_ref().unwrap().cells[i];
        smithay::utils::Point::from((f64::from(c.x + c.width / 2), f64::from(c.y + c.height / 2)))
    };
    let dragged = |name: &str| {
        let path = PathBuf::from("/d").join(name);
        DragSource::Icon {
            id: desktop::IconId::File(path.clone()),
            path,
            name: name.into(),
        }
    };
    let files = [dragged("a.txt"), dragged("b.txt")];
    let boxed = DropTarget::Zip("/d/box.zip".into());
    assert_eq!(
        h.state.drop_target_at(&files, on(&h, 0)),
        Some(boxed.clone())
    );
    assert_eq!(
        h.state.drop_target_at(&[], on(&h, 0)),
        Some(boxed.clone()),
        "another program's drag"
    );
    assert_eq!(h.state.drop_target_at(&files, on(&h, 1)), None, "no drop");
    let with_zip = [dragged("a.txt"), dragged("box.zip")];
    assert!(
        !matches!(
            h.state.drop_target_at(&with_zip, on(&h, 0)),
            Some(DropTarget::Zip(_))
        ),
        "the zip never takes itself"
    );

    h.state.drop_hilite(Some(&boxed));
    assert_eq!(h.state.desktop.as_ref().unwrap().drop_hilite, Some(0));
    h.state.drop_hilite(None);

    h.state.perform_all(&with_zip, &boxed, DropOp::Move);
    h.state
        .perform_all(&[dragged("box.zip")], &boxed, DropOp::Copy);
    assert_eq!(
        job_args(&h),
        [vec!["--add-to-zip", "/d/box.zip", "--", "/d/a.txt"]],
        "copies of the files but the zip, and no job for the zip alone"
    );
}

#[test]
fn a_launcher_unlights_under_a_drag_of_web_addresses_once_its_list_is_read() {
    use reprisefs::dropdata::{MOZ_URL, URI_LIST};
    use std::os::unix::fs::PermissionsExt;
    crate::spawn::record();
    // A program that is there, so the drop launches it and no box covers the next case.
    let bin = crate::harness::scratch().join("launcher-web-drop");
    std::fs::create_dir_all(&bin).unwrap();
    let editor = bin.join("editor");
    std::fs::write(&editor, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    crate::fsjobs::setup(&mut h.state);
    create(&mut h.state, "/d".into(), Default::default(), None);
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=editor\nExec={} %f\n",
        editor.display()
    );
    let app = apps::parse_desktop(&text, &"editor.desktop".parse().unwrap()).unwrap();
    h.state.desktop.as_mut().unwrap().entries = vec![DesktopEntry {
        target: Target::Launch(app.into()),
        shortcut: true,
        ..file("editor.desktop")
    }];
    h.state.relayout_desktop();
    let cell = h.state.desktop.as_ref().unwrap().cells[0];
    let at = (
        f64::from(cell.x + cell.width / 2),
        f64::from(cell.y + cell.height / 2),
    );
    let lit = |h: &crate::harness::Harness| h.state.desktop.as_ref().unwrap().drop_hilite;
    let mut c = h.connect();
    let from = h.map_toplevel(&mut c, "test.links", 300, 200);
    h.state.move_to(from.id, 500, 300);
    let cases: [(&[&str], &str, Option<bool>); 3] = [
        (&[URI_LIST, MOZ_URL], "https://a.test/", Some(false)),
        (&[URI_LIST, MOZ_URL], "file:///d/a.txt", Some(true)),
        (&[URI_LIST], "https://a.test/", None),
    ];
    for (mimes, list, files) in cases {
        h.pointer_to(600.0, 400.0);
        h.button(crate::input::BTN_LEFT, true);
        h.roundtrip(&mut c);
        c.start_drag_of(from.shell, mimes, format!("{list}\r\n").as_bytes());
        h.roundtrip(&mut c);
        assert!(h.state.drag_running(), "{list}: the drag started");
        c.side.source_sends.clear();
        h.pointer_to(at.0, at.1);
        h.roundtrip(&mut c);
        if files.is_some() {
            h.until("the list is read", |s| s.peeked_files().is_some());
            h.roundtrip(&mut c);
        }
        assert_eq!(h.state.peeked_files(), files, "{mimes:?} {list}");
        let takes = files != Some(false);
        assert_eq!(lit(&h), takes.then_some(0), "{mimes:?} {list}");
        assert_eq!(
            c.side.source_targets.last().cloned().flatten().is_some(),
            takes,
            "{mimes:?} {list}: what the source heard"
        );
        h.button(crate::input::BTN_LEFT, false);
        h.roundtrip(&mut c);
        h.until("the drag ends", |s| !s.drag_running());
        if files == Some(true) {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while c.side.source_ends.is_empty() {
                assert!(std::time::Instant::now() < end, "the drop never ended");
                h.roundtrip(&mut c);
                h.run_for(5);
            }
            assert_eq!(c.side.source_ends, [true], "the launcher took the drop");
            assert_eq!(c.side.source_sends, [URI_LIST], "the list is read once");
        }
        c.side.source_targets.clear();
        c.side.source_ends.clear();
    }
}

#[test]
fn files_dropped_on_a_launcher_icon_open_in_its_program() {
    use crate::dragview::{DragSource, DropOp, DropTarget};
    use std::os::unix::fs::PermissionsExt;
    crate::spawn::record();
    let bin = crate::harness::scratch().join("launcher-drop");
    std::fs::create_dir_all(&bin).unwrap();
    let editor = bin.join("editor");
    std::fs::write(&editor, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    create(&mut h.state, "/d".into(), Default::default(), None);
    let launcher = |name: &str, exec: String| DesktopEntry {
        target: Target::Launch(
            apps::parse_desktop(
                &format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n"),
                &format!("{name}.desktop").parse().unwrap(),
            )
            .unwrap()
            .into(),
        ),
        shortcut: true,
        ..file(&format!("{name}.desktop"))
    };
    h.state.desktop.as_mut().unwrap().entries = vec![
        launcher("editor", format!("{} %f", editor.display())),
        launcher("clock", "clock".into()),
        DesktopEntry {
            allow_launching: true,
            ..file("paint.desktop")
        },
        file("a.txt"),
    ];
    h.state.relayout_desktop();
    let on = |h: &crate::harness::Harness, i: usize| {
        let c = h.state.desktop.as_ref().unwrap().cells[i];
        smithay::utils::Point::from((f64::from(c.x + c.width / 2), f64::from(c.y + c.height / 2)))
    };
    let path = PathBuf::from("/d/a.txt");
    let files = [DragSource::Icon {
        id: desktop::IconId::File(path.clone()),
        path,
        name: "a.txt".into(),
    }];

    let target = h.state.drop_target_at(&files, on(&h, 0));
    let Some(DropTarget::Launch { path, app }) = &target else {
        panic!("the launcher takes files: {target:?}");
    };
    assert_eq!(
        (app.name.as_str(), path.as_path()),
        ("editor", std::path::Path::new("/d/editor.desktop"))
    );
    assert_eq!(
        h.state.drop_target_at(&[], on(&h, 0)),
        target,
        "another program's drag"
    );
    assert_eq!(
        h.state.drop_target_at(&files, on(&h, 1)),
        None,
        "a launcher that takes no files"
    );
    assert_eq!(
        h.state.drop_target_at(&[], on(&h, 2)),
        None,
        "a launcher not allowed to launch yet"
    );
    let target = target.unwrap();
    h.state.drop_hilite(Some(&target));
    assert_eq!(h.state.desktop.as_ref().unwrap().drop_hilite, Some(0));
    h.state.drop_hilite(None);

    h.state.perform_all(&files, &target, DropOp::Copy);
    let started = crate::spawn::recorded();
    assert_eq!(started.len(), 1, "{started:?}");
    assert!(started[0].contains("editor"), "{started:?}");
    assert!(job_args(&h).is_empty(), "no file job");
}

#[test]
fn paste_on_a_zip_icon_puts_the_clipboard_files_into_it_and_greys_on_a_read_only_zip() {
    crate::spawn::record();
    let (mut h, desk) = desktop_in("desktop-paste-zip", &["a.txt", "box.zip", "shut.zip"]);
    for (name, writes) in [("box.zip", true), ("shut.zip", false)] {
        let i = icon(&h, name);
        h.state.desktop.as_mut().unwrap().entries[i].zip = Some(crate::desktop::Zip {
            writes,
            locked: false,
        });
    }
    let paste = |h: &mut crate::harness::Harness, name: &str| {
        let at = icon(h, name);
        let (items, commands) = h.state.icon_menu_rows(at).unwrap();
        let at = commands
            .iter()
            .position(|c| *c == Some(DesktopCommand::PasteInto));
        at.map(|at| matches!(&items[at], MenuItem::Entry { label, enabled, .. } if label == "Paste" && *enabled))
    };
    assert_eq!(
        paste(&mut h, "box.zip"),
        Some(false),
        "greyed with nothing copied"
    );

    let clip = crate::clipboard::FileClip {
        paths: vec![desk.join("a.txt")],
        cut: false,
    };
    h.state
        .clip_offer_each(crate::clipboard::file_offers(&clip).unwrap(), Mark::Host);
    assert_eq!(paste(&mut h, "box.zip"), Some(true));
    assert_eq!(paste(&mut h, "shut.zip"), Some(false), "greyed");
    assert_eq!(paste(&mut h, "a.txt"), None);
    let zip = desk.join("box.zip");
    h.state.desktop_command(
        DesktopCommand::PasteInto,
        Some(desktop::IconId::File(zip.clone())),
    );
    let a = desk.join("a.txt");
    assert_eq!(
        job_args(&h),
        [vec![
            "--add-to-zip".to_string(),
            zip.display().to_string(),
            "--".into(),
            a.display().to_string(),
        ]]
    );
}

#[test]
fn a_lone_zip_that_takes_files_offers_its_password_rows_and_runs_them_in_explorer() {
    use reprisefs::zipwrite::Rekey;
    crate::spawn::record();
    let (mut h, desk) = desktop_in("desktop-zip-password", &["box.zip", "lock.zip", "shut.zip"]);
    for (name, writes, locked) in [
        ("box.zip", true, false),
        ("lock.zip", true, true),
        ("shut.zip", false, false),
    ] {
        let i = icon(&h, name);
        h.state.desktop.as_mut().unwrap().entries[i].zip =
            Some(crate::desktop::Zip { writes, locked });
    }
    let rows = |h: &mut crate::harness::Harness, name: &str| {
        let at = icon(h, name);
        let (items, commands) = h.state.icon_menu_rows(at).unwrap();
        (items.iter().zip(&commands))
            .filter_map(|(item, c)| match (item, c) {
                (MenuItem::Entry { label, .. }, Some(DesktopCommand::ZipPassword(r))) => {
                    Some((label.clone(), *r))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows(&mut h, "box.zip"),
        [("Add a Password...".into(), Rekey::Add)]
    );
    assert_eq!(
        rows(&mut h, "lock.zip"),
        [
            ("Remove Password...".into(), Rekey::Remove),
            ("Change Password...".into(), Rekey::Change),
        ]
    );
    assert_eq!(
        rows(&mut h, "shut.zip"),
        [],
        "a read-only zip takes no password"
    );

    let zip = desk.join("box.zip");
    h.state.desktop_command(
        DesktopCommand::ZipPassword(Rekey::Add),
        Some(desktop::IconId::File(zip.clone())),
    );
    assert_eq!(
        job_args(&h),
        [vec![
            "--zip-password".to_string(),
            "add".into(),
            zip.display().to_string(),
        ]]
    );
}

#[test]
fn a_paste_beside_its_source_selects_the_copy_once_the_desktop_lists_it() {
    use crate::dragview::{DropOp, DropTarget};
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let desk = crate::harness::scratch().join("desktop-paste-selects");
    std::fs::create_dir_all(&desk).unwrap();
    let a = desk.join("a.txt");
    std::fs::write(&a, "").unwrap();
    std::fs::write(desk.join("Copy of a.txt"), "").unwrap();
    create(&mut h.state, desk.clone(), Default::default(), None);
    h.state.rescan_desktop();
    let index = |h: &crate::harness::Harness, name: &str| {
        let view = h.state.desktop.as_ref().unwrap();
        view.entries.iter().position(|e| e.name == name).unwrap()
    };
    let i = index(&h, "a.txt");
    h.state
        .desktop
        .as_mut()
        .unwrap()
        .selection
        .set_only(Some(i));

    let view = h.state.desktop.as_ref().unwrap();
    let sources = crate::iconedit::clip_sources(&view.entries, std::slice::from_ref(&a));
    let here = crate::dragview::Found {
        here: HashSet::from([a.clone()]),
        ..Default::default()
    };
    h.state.put_all(
        &sources,
        &DropTarget::Desktop((0, 3).into()),
        DropOp::Copy,
        &here,
    );
    std::fs::write(desk.join("Copy of a (2).txt"), "").unwrap();
    h.state.rescan_desktop();

    let copy = index(&h, "Copy of a (2).txt");
    assert_eq!(
        h.state.desktop.as_ref().unwrap().selection.set,
        BTreeSet::from([copy]),
        "the copy, numbered past the taken name, is selected in place of its source"
    );
}

#[test]
fn a_pasted_file_that_keep_both_numbers_lands_beside_the_old_one_and_is_selected() {
    use crate::dragview::{DragSource, DropOp, DropTarget};
    crate::spawn::record();
    let (mut h, desk) = desktop_in("desktop-paste-beside", &["a.txt", "z.txt"]);
    let old = icon(&h, "a.txt");
    h.state
        .desktop
        .as_mut()
        .unwrap()
        .selection
        .set_only(Some(old));
    let files = ["a.txt", "b.txt"].map(|n| DragSource::file(desk.join("../elsewhere").join(n)));
    let target = DropTarget::Desktop((3, 1).into());
    h.state
        .put_all(&files, &target, DropOp::Copy, &Default::default());
    for landed in ["a (2).txt", "b.txt"] {
        std::fs::write(desk.join(landed), "").unwrap();
    }
    h.state.rescan_desktop();

    let grid = h.state.desktop_grid();
    let area = h.state.desks()[0].area;
    let at = |name: &str| {
        let r = cell_of(&h, name);
        crate::desktop::cell_at(grid, area, r.x, r.y)
    };
    let (col, row) = at("a.txt");
    assert_eq!(at("z.txt"), (col, row + 1));
    let next = "the free cell nearest the old one";
    assert_eq!(at("a (2).txt"), (col, row + 2), "{next}");
    assert_eq!(at("b.txt"), (3, 1), "where it was pasted");
    let view = h.state.desktop.as_ref().unwrap();
    let picked = ["a (2).txt", "b.txt"].map(|n| icon(&h, n));
    assert_eq!(view.selection.set, BTreeSet::from(picked));
}

#[test]
fn a_pasted_folder_or_a_name_two_files_want_lands_beside_the_old_icon_and_is_selected() {
    use crate::dragview::{DragSource, DropOp, DropTarget};
    crate::spawn::record();
    let (mut h, desk) = desktop_in("desktop-paste-numbers", &["a.txt"]);
    let from = desk.with_file_name("desktop-paste-numbers-from");
    for dir in [&desk, &from] {
        std::fs::create_dir_all(dir.join("photos.2024")).unwrap();
    }
    h.state.rescan_desktop();
    let paths = ["photos.2024", "a.txt", "a (2).txt"].map(|n| from.join(n));
    let found = crate::dragview::in_folder(paths.to_vec(), &desk);
    let target = DropTarget::Desktop((3, 1).into());
    let sources = paths.map(DragSource::file);
    h.state.put_all(&sources, &target, DropOp::Copy, &found);
    let landed = ["photos.2024 (2)", "a (3).txt", "a (2).txt"];
    for name in landed {
        std::fs::write(desk.join(name), "").unwrap();
    }
    h.state.rescan_desktop();

    let grid = h.state.desktop_grid();
    let area = h.state.desks()[0].area;
    let at = |name: &str| {
        let r = cell_of(&h, name);
        crate::desktop::cell_at(grid, area, r.x, r.y)
    };
    let (col, row) = at("a.txt");
    assert_eq!(at("photos.2024"), (col, row + 1));
    let next = "the next free cell down the column of the old one";
    assert_eq!(at("photos.2024 (2)"), (col, row + 2), "{next}");
    assert_eq!(at("a (3).txt"), (col, row + 3), "{next}");
    assert_eq!(at("a (2).txt"), (3, 1), "where it was pasted");
    let view = h.state.desktop.as_ref().unwrap();
    assert_eq!(
        view.selection.set,
        BTreeSet::from(landed.map(|n| icon(&h, n)))
    );
}

#[test]
fn keep_both_on_a_full_desktop_leaves_the_old_icon_on_its_cell() {
    use crate::dragview::{DragSource, DropOp, DropTarget};
    crate::spawn::record();
    let (mut h, desk) = desktop_in("desktop-paste-full", &["a.txt"]);
    let (grid, area) = (h.state.desktop_grid(), h.state.desks()[0].area);
    let cells = (area.width / grid.w + 1) * (area.height / grid.h + 1);
    for i in 0..cells {
        std::fs::write(desk.join(format!("f{i:04}.txt")), "").unwrap();
    }
    h.state.rescan_desktop();
    let old = cell_of(&h, "a.txt");
    let file = DragSource::file(desk.join("../elsewhere/a.txt"));
    let target = DropTarget::Desktop((3, 1).into());
    h.state
        .put_all(&[file], &target, DropOp::Copy, &Default::default());
    std::fs::write(desk.join("a (2).txt"), "").unwrap();
    h.state.rescan_desktop();
    assert_eq!(cell_of(&h, "a.txt"), old);
    assert_ne!(cell_of(&h, "a (2).txt"), old);
}

#[test]
fn two_pastes_landing_in_one_scan_select_both_and_a_changed_selection_stays() {
    use crate::dragview::{DropOp, DropTarget};
    crate::spawn::record();
    let (mut h, desk) = desktop_in("desktop-paste-two", &["a.txt", "b.txt", "c.txt"]);
    let paste = |h: &mut crate::harness::Harness, name: &str| {
        let src = desk.join(name);
        let view = h.state.desktop.as_ref().unwrap();
        let sources = crate::iconedit::clip_sources(&view.entries, std::slice::from_ref(&src));
        let here = crate::dragview::Found {
            here: HashSet::from([src]),
            ..Default::default()
        };
        h.state.put_all(
            &sources,
            &DropTarget::Desktop((0, 3).into()),
            DropOp::Copy,
            &here,
        );
    };
    let selected = |h: &crate::harness::Harness| -> Vec<String> {
        let view = h.state.desktop.as_ref().unwrap();
        (view.selection.set.iter())
            .map(|&i| view.entries[i].name.clone())
            .collect()
    };
    paste(&mut h, "a.txt");
    paste(&mut h, "b.txt");
    std::fs::write(desk.join("Copy of a.txt"), "").unwrap();
    std::fs::write(desk.join("Copy of b.txt"), "").unwrap();
    h.state.rescan_desktop();
    assert_eq!(selected(&h), ["Copy of a.txt", "Copy of b.txt"]);

    paste(&mut h, "c.txt");
    let c = icon(&h, "c.txt");
    h.state
        .desktop
        .as_mut()
        .unwrap()
        .selection
        .set_only(Some(c));
    std::fs::write(desk.join("Copy of c.txt"), "").unwrap();
    h.state.rescan_desktop();
    assert_eq!(
        selected(&h),
        ["c.txt"],
        "the user's pick since the paste stays"
    );
}

#[test]
fn a_pasted_launcher_beside_its_source_is_selected_once_the_desktop_lists_it() {
    use crate::dragview::{DropOp, DropTarget};
    crate::spawn::record();
    let (mut h, desk) = desktop_in("desktop-paste-launcher", &[]);
    let src = desk.join("editor.desktop");
    std::fs::write(
        &src,
        "[Desktop Entry]\nType=Application\nName=Text Editor\nExec=true\n",
    )
    .unwrap();
    h.state.rescan_desktop();
    let i = icon(&h, "editor.desktop");
    h.state
        .desktop
        .as_mut()
        .unwrap()
        .selection
        .set_only(Some(i));
    let view = h.state.desktop.as_ref().unwrap();
    let sources = crate::iconedit::clip_sources(&view.entries, std::slice::from_ref(&src));
    let here = crate::dragview::Found {
        here: HashSet::from([src.clone()]),
        ..Default::default()
    };
    h.state.put_all(
        &sources,
        &DropTarget::Desktop((0, 3).into()),
        DropOp::Copy,
        &here,
    );
    std::fs::copy(&src, desk.join("Copy of editor.desktop")).unwrap();
    h.state.rescan_desktop();
    let copy = icon(&h, "Copy of editor.desktop");
    assert_eq!(
        h.state.desktop.as_ref().unwrap().selection.set,
        BTreeSet::from([copy]),
        "the launcher's copy is selected in place of its source"
    );
}

#[test]
fn a_cut_file_leaves_the_clipboard_once_its_move_has_ended_and_only_if_it_moved() {
    use crate::clipboard::{FileClip, file_offers};
    use crate::dragview::{DragSource, DropOp, DropTarget};
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let root = crate::harness::scratch().join("desktop-move-cut");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("dest")).unwrap();
    let (moved, kept) = (root.join("a.txt"), root.join("b.txt"));
    std::fs::write(&moved, "a").unwrap();
    std::fs::write(&kept, "b").unwrap();
    let cut = FileClip {
        cut: true,
        paths: vec![moved.clone(), kept.clone()],
    };
    h.state
        .clip_offer_each(file_offers(&cut).unwrap(), Mark::Host);
    let files = [
        DragSource::file(moved.clone()),
        DragSource::file(kept.clone()),
    ];
    let folder = DropTarget::Folder(root.join("dest"));
    h.state
        .put_all(&files, &folder, DropOp::Move, &Default::default());
    assert_eq!(job_args(&h).len(), 1, "one move in Explorer");
    assert_eq!(
        h.state.own_file_clip(),
        Some(cut),
        "the clipboard is left alone while the move runs"
    );
    std::fs::rename(&moved, root.join("dest/a.txt")).unwrap();
    h.state.file_jobs_ended();
    assert_eq!(
        h.state.own_file_clip(),
        Some(FileClip {
            cut: true,
            paths: vec![kept],
        }),
        "the file the move left in place stays cut"
    );
}

#[test]
fn a_start_menu_program_dropped_on_the_desktop_is_copied_there_without_explorer() {
    use crate::dragview::{DragSource, DropOp, DropTarget};
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    crate::fsjobs::setup(&mut h.state);
    let root = crate::harness::scratch().join("desktop-drop-program");
    let desk = root.join("Desktop");
    std::fs::create_dir_all(&desk).unwrap();
    let file = root.join("vim.desktop");
    let text = "[Desktop Entry]\nType=Application\nName=Vim\nExec=vim\n";
    std::fs::write(&file, text).unwrap();
    create(&mut h.state, desk.clone(), Default::default(), None);
    let app = DragSource::App {
        entry: reprisefs::apps::parse_desktop(text, &"vim.desktop".parse().unwrap())
            .unwrap()
            .into(),
        file,
    };
    let target = DropTarget::Desktop((0, 0).into());
    h.state
        .put_all(&[app], &target, DropOp::Copy, &Default::default());
    h.until("the launcher lands", |_| desk.join("vim.desktop").exists());
    assert!(h.state.filejobs.jobs.is_empty(), "no Explorer job");
}

#[test]
fn single_click_opens_an_icon_on_a_release_without_a_drag() {
    use reprisekit::selection::Mods;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    create(
        &mut h.state,
        "/home/u/Desktop".into(),
        Default::default(),
        None,
    );
    h.state.desktop.as_mut().unwrap().entries = vec![file("a.txt"), file("b.txt")];
    let pending = |h: &crate::harness::Harness| h.state.desktop.as_ref().unwrap().click_open;

    h.state.desktop_press(Some(1), (10, 10), 0, Mods::default());
    assert_eq!(
        pending(&h),
        None,
        "a double-click desktop opens on the second press"
    );

    h.state.config.folders.single_click = true;
    h.state
        .desktop_press(Some(0), (10, 10), 5000, Mods::default());
    assert_eq!(pending(&h), Some(0));
    assert!(
        h.state.desktop.as_ref().unwrap().selection.is(0),
        "the press selects"
    );
    h.state.settle_click(true);
    assert_eq!(pending(&h), None, "a drag opens nothing");
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    h.state.desktop_press(Some(1), (10, 10), 10000, ctrl);
    assert_eq!(pending(&h), None, "a Ctrl click only selects");
}

/// Lists `name` on the desktop at `desk`, a file that sorts before the ones shown.
fn land_first(h: &mut crate::harness::Harness, desk: &Path, name: &str) {
    std::fs::write(desk.join(name), "").unwrap();
    h.state.rescan_desktop();
    assert_eq!(icon(h, name) + 1, icon(h, "b.txt"));
}

/// Removes `name` from the desktop at `desk` and lists it again.
fn take_away(h: &mut crate::harness::Harness, desk: &Path, name: &str) {
    std::fs::remove_file(desk.join(name)).unwrap();
    h.state.rescan_desktop();
}

/// The names of the selected icons.
fn picked_names(h: &crate::harness::Harness) -> Vec<String> {
    let view = h.state.desktop.as_ref().unwrap();
    (view.selection.set.iter())
        .map(|&i| view.entries[i].name.clone())
        .collect()
}

#[test]
fn a_single_click_opens_the_icon_pressed_after_a_file_lands_before_it() {
    use reprisekit::selection::Mods;
    let (mut h, desk) = desktop_in("desktop-press-single", &["b.txt", "c.txt"]);
    h.state.config.folders.single_click = true;
    let pending = |h: &crate::harness::Harness| h.state.desktop.as_ref().unwrap().click_open;
    let b = icon(&h, "b.txt");
    h.state.desktop_press(Some(b), (10, 10), 0, Mods::default());
    land_first(&mut h, &desk, "a.txt");
    assert_eq!(pending(&h), Some(icon(&h, "b.txt")));

    take_away(&mut h, &desk, "b.txt");
    assert_eq!(pending(&h), None, "an icon that is gone opens nothing");
}

#[test]
fn a_held_back_click_selects_the_icon_pressed_after_a_file_lands_before_it() {
    use reprisekit::selection::Mods;
    let (mut h, desk) = desktop_in("desktop-press-held", &["b.txt", "c.txt"]);
    let both = |h: &mut crate::harness::Harness| {
        let set = BTreeSet::from([icon(h, "b.txt"), icon(h, "c.txt")]);
        h.state.desktop.as_mut().unwrap().selection.set = set;
    };
    both(&mut h);
    let b = icon(&h, "b.txt");
    h.state.desktop_press(Some(b), (10, 10), 0, Mods::default());
    land_first(&mut h, &desk, "a.txt");
    h.state.settle_click(false);
    assert_eq!(picked_names(&h), ["b.txt"]);

    both(&mut h);
    let b = icon(&h, "b.txt");
    h.state
        .desktop_press(Some(b), (10, 10), 5000, Mods::default());
    take_away(&mut h, &desk, "b.txt");
    h.state.settle_click(false);
    assert_eq!(picked_names(&h), ["c.txt"], "a gone icon gets no click");
}

#[test]
fn a_ctrl_marquee_keeps_the_icons_the_press_found_after_a_file_lands_before_them() {
    use reprisekit::selection::Mods;
    let (mut h, desk) = desktop_in("desktop-press-marquee", &["b.txt", "c.txt"]);
    let b = icon(&h, "b.txt");
    h.state.select_icon(Some(b));
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    h.state.desktop_press(None, (900, 600), 0, ctrl);
    land_first(&mut h, &desk, "a.txt");
    h.state.drag_marquee(940.0, 640.0);
    assert_eq!(picked_names(&h), ["b.txt"]);
}

#[test]
fn single_click_selects_the_icon_the_pointer_rests_on() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    create(
        &mut h.state,
        "/home/u/Desktop".into(),
        Default::default(),
        None,
    );
    h.state.desktop.as_mut().unwrap().entries = vec![file("a.txt"), file("b.txt")];
    h.state.relayout_desktop();
    let centre = |h: &crate::harness::Harness, i: usize| {
        let c = h.state.desktop.as_ref().unwrap().cells[i];
        (f64::from(c.x + c.width / 2), f64::from(c.y + c.height / 2))
    };
    let picked = |h: &crate::harness::Harness| h.state.desktop.as_ref().unwrap().selection.single();
    let rest = reprisekit::pointer::POINT_MS;

    let (x, y) = centre(&h, 1);
    h.pointer_to(x, y);
    h.run_for(rest + 200);
    assert_eq!(
        picked(&h),
        None,
        "a double-click desktop selects on a click"
    );

    h.state.config.folders.single_click = true;
    let (x, y) = centre(&h, 0);
    h.pointer_to(x, y);
    h.run_for(rest - 150);
    assert_eq!(picked(&h), None, "too soon");
    h.run_for(300);
    assert_eq!(picked(&h), Some(0), "the rest selects it");

    let (x, y) = centre(&h, 1);
    h.pointer_to(x, y);
    h.pointer_to(1000.0, 700.0);
    h.run_for(rest + 200);
    assert_eq!(picked(&h), Some(0), "passing over an icon selects nothing");
}

#[test]
fn a_boxing_look_marks_the_icon_under_the_pointer_and_the_keyboard_on_the_desktop() {
    for (config, boxed) in [("[appearance]\ninterface = \"glass\"\n", true), ("", false)] {
        let config = crate::config::Config::parse(config).unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        create(
            &mut h.state,
            "/home/u/Desktop".into(),
            Default::default(),
            None,
        );
        h.state.desktop.as_mut().unwrap().entries = vec![file("a.txt"), file("b.txt")];
        h.state.relayout_desktop();
        let c = h.state.desktop.as_ref().unwrap().cells[1];
        h.pointer_to(f64::from(c.x + c.width / 2), f64::from(c.y + c.height / 2));
        let view = h.state.desktop.as_ref().unwrap();
        let mark = |i: usize| view.drawn[i].as_ref().unwrap().mark;
        assert_eq!(
            mark(1).hot,
            boxed,
            "boxed {boxed}: the icon under the pointer"
        );
        assert!(!mark(0).hot, "boxed {boxed}: the other icon");
        assert!(!mark(1).dim, "boxed {boxed}: the desktop has the keyboard");
        assert_eq!(view.keyed, boxed.then_some(true));
    }
}

#[test]
fn a_read_running_when_a_rename_begins_is_dropped_so_the_renamed_icon_stays_selected() {
    let (mut h, _desk) = desktop_in("desktop-rename-stale-read", &["a.txt"]);
    let before = h.state.desktop.as_ref().unwrap().entries.clone();
    h.state.begin_rename(icon(&h, "a.txt"));
    h.state.rename_paste("b");
    h.state.desktop.as_mut().unwrap().scanning = true;
    h.state.commit_rename();
    h.state
        .desktop_scanned(before, Vec::new(), vec![crate::desktop::ICON_PX], None);
    let i = icon(&h, "b.txt");
    let view = h.state.desktop.as_ref().unwrap();
    assert!(
        !view.entries.iter().any(|e| e.name == "a.txt"),
        "a.txt is gone"
    );
    assert_eq!(view.selection.set, [i].into(), "b.txt is the selection");
    assert_eq!(view.selection.focus, Some(i), "b.txt has the focus");
}

#[test]
fn an_icons_new_name_of_another_type_waits_for_the_yes_to_the_question() {
    let (mut h, desk) = desktop_in("desktop-rename-ending", &["a.txt"]);
    crate::fsjobs::setup(&mut h.state);
    h.state.begin_rename(icon(&h, "a.txt"));
    let edit = h.state.desktop.as_mut().unwrap().rename.as_mut().unwrap();
    edit.1 = reprisekit::textedit::TextEdit::new("b.png", false);
    h.state.commit_rename();
    h.until("the question", |s| !s.dialogs.views.is_empty());
    assert!(desk.join("a.txt").exists(), "not renamed yet");
    let mut c = h.connect();
    let other = h.map_toplevel(&mut c, "test.other", 300, 200);
    h.state.focus_window(other.id);
    let no = h.state.dialogs.views[0].dialog.dismiss();
    h.state.apply_dialog(no);
    let edit = h.state.desktop.as_ref().unwrap().rename.as_ref();
    assert_eq!(edit.map(|(_, e)| e.text()), Some("b.png"), "typed again");
    assert!(h.state.desktop_has_keyboard(), "keys reach the rename box");
    h.state.commit_rename();
    h.until("the question again", |s| !s.dialogs.views.is_empty());
    let yes = crate::dialog::Outcome::RenameFile {
        path: h.state.desktop.as_ref().unwrap().entries[icon(&h, "a.txt")]
            .path
            .clone(),
        name: "b.png".into(),
    };
    h.state.apply_dialog(yes);
    assert!(h.state.dialogs.views.is_empty());
    h.until("the rename", |_| desk.join("b.png").exists());
    assert!(!desk.join("a.txt").exists());
}

#[test]
fn a_read_asked_for_during_a_rename_runs_once_the_rename_gives_up() {
    let (mut h, desk) = desktop_in("desktop-rename-holds-reads", &["a.txt"]);
    crate::fsjobs::setup(&mut h.state);
    h.state.fsjobs.deadline = Some(std::time::Duration::from_millis(50));
    h.state.fsjobs.hold_action_threads();
    h.state.begin_rename(icon(&h, "a.txt"));
    h.state.rename_paste("b");
    h.state.commit_rename();
    std::fs::write(desk.join("c.txt"), "").unwrap();
    h.state.rescan_desktop();
    assert!(
        !h.state.desktop.as_ref().unwrap().scanning,
        "no read starts while the rename runs"
    );
    h.until("the give-up", |s| !s.dialogs.views.is_empty());
    h.until("c.txt listed", |s| {
        (s.desktop.as_ref().unwrap().entries.iter()).any(|e| e.name == "c.txt")
    });
}

/// F2 on the desktop: the icon whose rename it began.
fn f2(h: &mut crate::harness::Harness) -> Option<usize> {
    const F2: u32 = 60;
    h.key(F2, true);
    h.key(F2, false);
    h.state
        .desktop
        .as_ref()
        .unwrap()
        .rename
        .as_ref()
        .map(|r| r.0)
}

#[test]
fn an_undone_rename_keeps_the_icon_selected_past_an_overlapping_read_and_f2_renames_it() {
    let (mut h, desk) = desktop_in("desktop-undo-rename-select", &["a.txt"]);
    h.state.focus_desktop();
    h.state.begin_rename(icon(&h, "a.txt"));
    h.state.rename_paste("b");
    h.state.commit_rename();
    assert!(desk.join("b.txt").exists(), "renamed");
    let before = h.state.desktop.as_ref().unwrap().entries.clone();
    h.state.desktop.as_mut().unwrap().scanning = true;
    ctrl_z(&mut h);
    assert!(desk.join("a.txt").exists(), "the rename undone");
    h.state
        .desktop_scanned(before, Vec::new(), vec![crate::desktop::ICON_PX], None);
    let i = icon(&h, "a.txt");
    let view = h.state.desktop.as_ref().unwrap();
    assert!(
        !view.entries.iter().any(|e| e.name == "b.txt"),
        "b.txt is gone"
    );
    assert_eq!(view.selection.set, [i].into(), "a.txt is the selection");
    assert_eq!(view.selection.focus, Some(i), "a.txt has the focus");
    assert_eq!(f2(&mut h), Some(i), "F2 renames a.txt");
}

#[test]
fn an_undone_move_or_delete_selects_the_icon_explorer_puts_back_and_f2_renames_it() {
    use reprisefs::undo::Undoable;
    for (name, deleted) in [
        ("desktop-undo-move-select", false),
        ("desktop-undo-delete-select", true),
    ] {
        let (mut h, desk) = desktop_in(name, &["y.txt"]);
        h.state.focus_desktop();
        let away = desk.parent().unwrap().join(format!("{name}-x.txt"));
        std::fs::write(&away, "").unwrap();
        let back = desk.join("x.txt");
        let undo = if deleted {
            Undoable::Trash(reprisefs::trash::Trashed {
                original: back.clone(),
                name: "x.txt".into(),
                files: away.clone(),
                info: away.with_extension("trashinfo"),
                deleted: None,
            })
        } else {
            Undoable::Move {
                from: back.clone(),
                to: away.clone(),
                listed: false,
                id: None,
                left: None,
                link: None,
            }
        };
        h.state.desktop.as_ref().unwrap().undos.push(undo);
        crate::spawn::record();
        ctrl_z(&mut h);
        let job = h.state.filejobs.jobs.last().expect("an Explorer job");
        assert_eq!(job.args[0], "--undo", "{name}: Explorer undoes it");
        std::fs::rename(&away, &back).unwrap();
        h.state.rescan_desktop();
        let i = icon(&h, "x.txt");
        let view = h.state.desktop.as_ref().unwrap();
        assert_eq!(
            view.selection.set,
            [i].into(),
            "{name}: x.txt is the selection"
        );
        assert_eq!(view.selection.focus, Some(i), "{name}: x.txt has the focus");
        assert_eq!(f2(&mut h), Some(i), "{name}: F2 renames x.txt");
    }
}

#[test]
fn a_picture_alone_lights_paste_but_not_paste_shortcut() {
    let (items, _) = desktop_menu(Pastable::Picture, true, None, false);
    let live = |label: &str| {
        items
            .iter()
            .any(|i| matches!(i, MenuItem::Entry { label: l, enabled: true, .. } if l == label))
    };
    assert!(live("Paste"));
    assert!(!live("Paste Shortcut"), "it links files only");
}

#[test]
fn a_pasted_picture_lands_as_a_new_file_in_its_rename() {
    use reprisefs::stillfile::{Pixels, PngLevel, Still};
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let desk = crate::harness::scratch().join("desktop-paste-picture");
    let _ = std::fs::remove_dir_all(&desk);
    std::fs::create_dir_all(&desk).unwrap();
    create(&mut h.state, desk.clone(), Default::default(), None);
    h.state.config.screenshot.format = repriseconf::config::ShotFormat::Jpg;
    let png = reprisefs::stillfile::encode(
        Pixels::Rgb(&[0, 128, 255]),
        1,
        1,
        &Still::Png(PngLevel::Fast),
    );
    let png: std::sync::Arc<[u8]> = png.unwrap().into();
    h.state
        .clip_offer_each(vec![("image/png".to_string(), png)], Mark::Host);
    assert!(h.state.clip_has_image() && !h.state.clip_has_files());

    h.state.desktop_command(DesktopCommand::Paste, None);

    let names: Vec<String> = std::fs::read_dir(&desk)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let [name] = &names[..] else {
        panic!("one file: {names:?}")
    };
    assert!(
        name.starts_with("Pasted image ") && name.ends_with(".jpg"),
        "{name}"
    );
    let view = h.state.desktop.as_ref().unwrap();
    let (i, _) = view.rename.as_ref().expect("its rename begins");
    assert_eq!(&view.entries[*i].name, name);
}

#[test]
fn new_shortcut_runs_the_wizard_in_explorer_and_its_launcher_lands_selected_out_of_rename() {
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let desk = crate::harness::scratch().join("desktop-new-shortcut");
    let _ = std::fs::remove_dir_all(&desk);
    std::fs::create_dir_all(&desk).unwrap();
    create(&mut h.state, desk.clone(), Default::default(), None);

    h.state.desktop_command(DesktopCommand::NewShortcut, None);
    let d = desk.display().to_string();
    assert_eq!(job_args(&h), [vec!["--new-shortcut", &d]]);

    std::fs::write(desk.join("notes.txt"), "").unwrap();
    std::fs::write(
        desk.join("htop.desktop"),
        "[Desktop Entry]\nType=Application\nName=htop\nExec=htop\n",
    )
    .unwrap();
    h.state.rescan_desktop();
    let view = h.state.desktop.as_ref().unwrap();
    assert!(
        view.rename.is_none(),
        "the wizard named it, so no rename begins"
    );
    let i = (view.entries.iter())
        .position(|e| e.name == "htop.desktop")
        .expect("the launcher is shown");
    assert_eq!(view.selection.set, BTreeSet::from([i]), "it alone selected");
}

#[test]
fn a_rename_typed_across_an_extensions_flip_keeps_the_files_extension() {
    for hide in [true, false] {
        let name = format!("desktop-rename-flip-{hide}");
        let (mut h, desk) = desktop_in(&name, &["report.txt"]);
        h.state.config.folders.hide_extensions = hide;
        h.state.rescan_desktop();
        h.state.begin_rename(icon(&h, "report.txt"));
        let typed = if hide { "summary" } else { "summary.txt" };
        let view = h.state.desktop.as_mut().unwrap();
        view.rename.as_mut().unwrap().1.set_text(typed);
        h.state.config.folders.hide_extensions = !hide;
        h.state.rescan_desktop();
        h.state.commit_rename();
        let mut left: Vec<String> = std::fs::read_dir(&desk)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["summary.txt"],
            "typed {typed:?} with hide_extensions {hide}"
        );
    }
}

/// The Quick Launch button of the trusted launcher `name.desktop` holding `exec` (and `more`
/// keys), written into `quick` as a launcher copy is; None where `quick` takes no user xattrs.
fn quick_launcher(
    quick: &Path,
    name: &str,
    exec: &str,
    more: &str,
) -> Option<crate::config::QuickLaunchEntry> {
    std::fs::create_dir_all(quick).unwrap();
    let path = quick.join(format!("{name}.desktop"));
    let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n{more}");
    std::fs::write(&path, text).unwrap();
    crate::harness::trust_launcher(&path);
    if reprisefs::apps::read_trusted(&path).is_none() {
        eprintln!("SKIPPED: {} takes no user xattrs", quick.display());
        return None;
    }
    let items = crate::quicklaunch::scan(quick, "foot").items;
    let file = format!("{name}.desktop");
    Some(items.into_iter().find(|i| i.file == file).unwrap().entry)
}

fn last_box(h: &crate::harness::Harness) -> String {
    let v = h.state.dialogs.views.last().expect("a box");
    v.dialog.text.clone()
}

/// Nothing but a folder reaches `xdg-open`, which would start a program's handler unasked.
#[test]
fn a_document_shortcut_opens_its_file_as_the_files_icon_does_and_a_folder_with_xdg_open() {
    use std::os::unix::fs::PermissionsExt;
    crate::harness::stand_in_xdg_open();
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.config.confirm_scripts = false;
    let dir = crate::harness::scratch().join("doc-shortcut");
    std::fs::create_dir_all(&dir).unwrap();
    let notes = dir.join("Notes.desktop");
    std::fs::write(
        &notes,
        "[Desktop Entry]\nType=Application\nName=Notes\nExec=true\n",
    )
    .unwrap();
    let quick = dir.join("quick");
    let Some(open_notes) =
        quick_launcher(&quick, "Open", &format!("xdg-open {}", notes.display()), "")
    else {
        return;
    };
    let crate::config::Action::LaunchFile(app) = &open_notes.action else {
        panic!(
            "a launcher copy plans at each launch: {:?}",
            open_notes.action
        );
    };
    h.state.run_action(&open_notes.action, 0);
    assert_eq!(h.state.dialogs.views.len(), 1, "the launcher box asks");
    h.state.close_dialog_at(0);
    h.state.launch_launcher((**app).clone());
    assert_eq!(
        h.state.dialogs.views.len(),
        1,
        "so does the desktop's double click"
    );
    h.state.close_dialog_at(0);
    assert!(crate::spawn::recorded().is_empty(), "nothing ran");
    let plan = reprisefs::apps::launch_plan(app, "foot").unwrap();
    assert_eq!(plan.opens().map(|doc| &doc.file), Some(&notes));
    std::fs::set_permissions(&notes, std::fs::Permissions::from_mode(0o755)).unwrap();
    h.state.launch_plan(&plan);
    assert_eq!(h.state.dialogs.views.len(), 1, "with the bit it asks too");
    h.state.close_dialog_at(0);

    h.state.config.confirm_scripts = true;
    let tool = dir.join("tool");
    std::fs::write(&tool, b"\x7fELF\x02\x01\x01").unwrap();
    // As every file on a FAT or exFAT drive is.
    let picture = dir.join("Holiday.jpg");
    std::fs::write(&picture, "#!/bin/sh\n").unwrap();
    for program in [&tool, &picture] {
        std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let folder = dir.join("Backup.zip");
    std::fs::create_dir_all(&folder).unwrap();
    let link = dir.join("link");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&tool, &link).unwrap();
    let mut open = |n: usize, target: &Path| {
        let exec = format!("xdg-open {}", target.display());
        let shortcut = quick_launcher(&quick, &format!("Doc{n}"), &exec, "").unwrap();
        crate::spawn::record();
        h.state.run_action(&shortcut.action, 0);
        let boxes = h.state.dialogs.views.len();
        let asks = (boxes == 1).then(|| asked(&h)[0].clone());
        (0..boxes).for_each(|_| h.state.close_dialog_at(0));
        (asks, crate::spawn::recorded())
    };
    for (n, target) in [&tool, &picture, &link].into_iter().enumerate() {
        let (asks, recorded) = open(n, target);
        match asks {
            Some(crate::dialog::Outcome::Script { path, .. }) => assert_eq!(&path, target),
            other => panic!("{}: {other:?}", target.display()),
        }
        assert!(recorded.is_empty(), "nothing ran: {recorded:?}");
    }
    let allowed = dir.join("Allowed.desktop");
    std::fs::write(
        &allowed,
        "[Desktop Entry]\nType=Application\nName=Allowed\nExec=true --allowed\n",
    )
    .unwrap();
    crate::harness::trust_launcher(&allowed);
    let (asks, recorded) = open(4, &allowed);
    assert!(
        asks.is_none() && recorded.len() == 1 && recorded[0].ends_with("/true"),
        "a launcher the person allowed launches: {asks:?} {recorded:?}"
    );
    let (asks, recorded) = open(3, &folder);
    assert!(
        asks.is_none() && recorded.len() == 1 && recorded[0].ends_with("reprise-explorer"),
        "{recorded:?}"
    );
}

#[test]
fn a_menu_entry_or_action_that_opens_a_program_asks_as_the_files_icon_does() {
    use std::os::unix::fs::PermissionsExt;
    crate::harness::stand_in_xdg_open();
    crate::spawn::record();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("menu-doc");
    std::fs::create_dir_all(&dir).unwrap();
    let tool = dir.join("tool");
    std::fs::write(&tool, b"\x7fELF\x02\x01\x01").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let exec = format!("xdg-open {}", tool.display());
    let action = format!("Actions=go;\n\n[Desktop Action go]\nName=Go\nExec={exec}\n");
    let entry = |keys: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName=Tool\n{keys}");
        reprisefs::apps::parse_desktop_any(&text, &"tool.desktop".parse().unwrap()).unwrap()
    };
    let asks = |h: &mut crate::harness::Harness, what: &str| {
        assert_eq!(h.state.dialogs.views.len(), 1, "{what} asks");
        match &asked(h)[0] {
            crate::dialog::Outcome::Script { path, .. } => assert_eq!(path, &tool, "{what}"),
            other => panic!("{what}: {other:?}"),
        }
        h.state.close_dialog_at(0);
        assert!(crate::spawn::recorded().is_empty(), "{what}: nothing ran");
    };
    h.state.launch_app(&entry(&format!("Exec={exec}\n")));
    asks(&mut h, "the entry");
    h.state
        .launch_app(&entry(&format!("Terminal=true\nExec={exec}\n")));
    asks(&mut h, "an entry for a terminal");
    let with_action = entry(&format!("Exec=true\n{action}"));
    h.state
        .launch_action(&with_action, &with_action.actions[0].clone());
    asks(&mut h, "its action");
    h.state.launch_launcher_action(with_action, "go".into());
    asks(&mut h, "a launcher copy's action");
}

#[test]
fn a_shortcut_to_a_folder_opens_explorer_and_one_to_another_computer_is_refused() {
    crate::harness::stand_in_xdg_open();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = crate::harness::scratch().join("folder-doc");
    // What xdg-open reads `file://x/usr` as in this folder.
    std::fs::create_dir_all(dir.join("x")).unwrap();
    std::fs::write(dir.join("x/usr"), "MZ").unwrap();
    type Start = fn(&mut crate::compositor::State, reprisefs::apps::AppEntry);
    let starts: [(&str, Start); 4] = [
        ("menu entry", |s, e| s.launch_app(&e)),
        ("its action", |s, e| s.launch_action(&e, &e.actions[0])),
        ("launcher", |s, e| s.launch_launcher(e)),
        ("its action", |s, e| {
            s.launch_launcher_action(e, "go".into())
        }),
    ];
    for (what, start) in starts {
        for (exec, opens) in [
            (format!("xdg-open {}", dir.display()), true),
            ("xdg-open file://x/usr".into(), false),
        ] {
            let text = format!(
                "[Desktop Entry]\nType=Application\nName=Tool\nPath={}\nExec={exec}\n\
                 Actions=go;\n\n[Desktop Action go]\nName=Go\nExec={exec}\n",
                dir.display()
            );
            let id = "tool.desktop".parse().unwrap();
            crate::spawn::record();
            start(
                &mut h.state,
                reprisefs::apps::parse_desktop_any(&text, &id).unwrap(),
            );
            let recorded = crate::spawn::recorded();
            let boxes = h.state.dialogs.views.len();
            (0..boxes).for_each(|_| h.state.close_dialog_at(0));
            if opens {
                assert_eq!((recorded.len(), boxes), (1, 0), "{what}: {recorded:?}");
                assert!(recorded[0].ends_with("reprise-explorer"), "{recorded:?}");
            } else {
                assert_eq!((recorded.len(), boxes), (0, 1), "{what}: {recorded:?}");
            }
        }
    }
}

#[test]
fn a_trusted_launcher_breaking_a_rule_says_why_in_the_error_box() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let quick = crate::harness::scratch().join("rule-quick");
    let Some(tool) = quick_launcher(&quick, "Tool", "./tool --go", "") else {
        return;
    };
    h.state.run_action(&tool.action, 0);
    let text = last_box(&h);
    assert!(
        text.contains("'Tool'")
            && text.contains("its program is a relative path and it names no folder to start in."),
        "{text}"
    );
}

/// Changed in place, or restored without its xattr.
#[test]
fn a_quick_launch_copy_that_lost_its_marker_is_refused_and_says_why() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let quick = crate::harness::scratch().join("lost-quick");
    let more = "Actions=new;\n\n[Desktop Action new]\nName=New\nExec=true --new\n";
    if quick_launcher(&quick, "Edited", "true", more).is_none() {
        return;
    }
    let edited = quick.join("Edited.desktop");
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&edited)
        .unwrap();
    f.write_all(b"# changed\n").unwrap();
    drop(f);
    let restored = quick.join("Restored.desktop");
    std::fs::write(
        &restored,
        "[Desktop Entry]\nType=Application\nName=Restored\nExec=true\n",
    )
    .unwrap();
    std::fs::set_permissions(&restored, std::fs::Permissions::from_mode(0o744)).unwrap();
    let action = quick.join("Action.desktop");
    std::fs::write(
        &action,
        "[Desktop Entry]\nType=Application\nName=Action\nExec=true\nX-Reprise-Action=showdesktop\n",
    )
    .unwrap();
    std::fs::set_permissions(&action, std::fs::Permissions::from_mode(0o744)).unwrap();
    let plain = quick.join("Plain.desktop");
    std::fs::write(
        &plain,
        "[Desktop Entry]\nType=Application\nName=Plain\nExec=true\n",
    )
    .unwrap();

    let items = crate::quicklaunch::scan(&quick, "foot").items;
    let item = |file: &str| items.iter().find(|i| i.file == file).unwrap();
    for (file, name) in [
        ("Edited.desktop", "Edited"),
        ("Restored.desktop", "Restored"),
        ("Action.desktop", "Action"),
    ] {
        let it = item(file);
        assert!(it.app.is_none(), "{file}: no jump list tasks or files");
        h.state.run_action(&it.entry.action, 0);
        let text = last_box(&h);
        assert!(
            text.contains(&format!("'{name}'")) && text.contains("no longer allowed to launch"),
            "{file}: {text}"
        );
    }
    assert!(
        matches!(
            item("Plain.desktop").entry.action,
            crate::config::Action::Exec { argv: Ok(_), .. }
        ),
        "a plain copy runs as the menu runs it"
    );
}

#[test]
fn a_file_arriving_while_the_area_just_changed_pins_its_cell_once_the_area_settles() {
    let (mut h, desk) = desktop_in("desktop-area-settle", &["old.txt"]);
    let view = h.state.desktop.as_mut().unwrap();
    assert!(view.positions.contains_key("old.txt"));
    let now = std::time::Instant::now();
    assert!(
        view.area_settling(&[Rect::new(0, 0, 300, 200)], now)
            .is_some()
    );
    std::fs::write(desk.join("new.txt"), "").unwrap();
    h.state.rescan_desktop();
    let view = h.state.desktop.as_mut().unwrap();
    assert!(
        !view.positions.contains_key("new.txt"),
        "the area changed this instant"
    );
    assert!(view.area_timer.is_some(), "a layout waits for the area");
    view.area_changed = now.checked_sub(std::time::Duration::from_secs(3));
    h.state.relayout_desktop();
    let view = h.state.desktop.as_ref().unwrap();
    assert!(view.positions.contains_key("new.txt"), "the area settled");
}

#[test]
fn a_lone_picture_sets_the_background_and_edits_in_paint() {
    use DesktopCommand::{Edit, Rotate, SetBackground};
    crate::spawn::record();
    let (mut h, desk) = desktop_in("desktop-picture-verbs", &["cat.png", "anim.gif", "dog.jpg"]);
    let commands = |h: &mut crate::harness::Harness, name: &str| {
        let at = icon(h, name);
        h.state.icon_menu_rows(at).unwrap().1
    };
    let cat = commands(&mut h, "cat.png");
    let edit = cat.iter().position(|c| *c == Some(Edit)).expect("Edit");
    assert_eq!(
        cat[edit + 1..edit + 4],
        [Some(Rotate(true)), Some(Rotate(false)), Some(SetBackground)]
    );
    let gif = commands(&mut h, "anim.gif");
    assert!(!gif.contains(&Some(Edit)) && !gif.contains(&Some(SetBackground)));

    let both = [icon(&h, "cat.png"), icon(&h, "dog.jpg")];
    h.state.desktop.as_mut().unwrap().selection.set = both.into_iter().collect();
    let two = commands(&mut h, "cat.png");
    assert!(two.contains(&Some(Edit)));
    assert!(
        !two.contains(&Some(SetBackground)),
        "only on a lone picture"
    );

    let cat = desk.join("cat.png");
    h.state
        .desktop_command(Edit, Some(desktop::IconId::File(cat.clone())));
    assert_eq!(crate::spawn::recorded(), ["reprise-paint", "reprise-paint"]);

    h.state.config_path = desk.join("config.toml");
    h.state.desktop.as_mut().unwrap().selection.clear();
    h.state
        .desktop_command(SetBackground, Some(desktop::IconId::File(cat.clone())));
    let config = std::fs::read_to_string(&h.state.config_path).unwrap();
    assert!(
        config.contains(&format!("image = \"{}\"", cat.display())),
        "{config}"
    );
}

#[test]
fn the_desktop_and_the_type_tree_never_wait_on_a_stopped_home() {
    if !crate::harness::in_child_with_mounts(
        "desktopview::tests::the_desktop_and_the_type_tree_never_wait_on_a_stopped_home",
    ) {
        return;
    }
    let mut h = crate::harness::Harness::new();
    crate::fsjobs::setup(&mut h.state);
    let mime = reprisexdg::data_home().expect("a data home").join("mime");
    let config = reprisexdg::config_home().expect("a config home");
    std::fs::create_dir_all(&mime).expect("mkdir");
    std::fs::create_dir_all(&config).expect("mkdir");
    let stopped = [
        crate::harness::StoppedMount::over(&mime),
        crate::harness::StoppedMount::over(&config),
    ];
    super::setup(&mut h.state);
    let tree = reprisefs::mimetree::MimeTree::shared();
    assert!(
        tree.is_a("text/x-csrc", "text/plain"),
        "the implied rules hold"
    );
    h.dispatch();
    drop(stopped);
}

#[test]
fn changes_that_come_while_the_system_gives_no_thread_are_read_once_it_does() {
    if !crate::harness::in_child(
        "desktopview::tests::changes_that_come_while_the_system_gives_no_thread_are_read_once_it_does",
    ) {
        return;
    }
    let mut h = crate::harness::Harness::new();
    crate::fsjobs::setup(&mut h.state);
    let folder = crate::harness::scratch().join("no-thread-config");
    std::fs::create_dir_all(&folder).unwrap();
    let config = folder.join("config.toml");
    h.state.config_path = config.clone();
    crate::configwatch::setup(&mut h.state, crate::configwatch::stamp(&config));
    let apps = reprisexdg::data_home().unwrap().join("applications");
    std::fs::create_dir_all(&apps).unwrap();
    crate::appindex::setup(&mut h.state);
    let (mut h, desk) = desktop_on(h, "desktop-no-thread", &["a.txt"], BTreeMap::new(), |_| {});
    let shown = |s: &crate::compositor::State, name: &str| {
        (s.desktop.as_ref()).is_some_and(|v| v.entries.iter().any(|e| e.name == name))
    };
    h.until("the first reads", |s| {
        let desktop = s.desktop.as_ref().unwrap();
        shown(s, "a.txt")
            && !desktop.scanning
            && desktop.settle.is_none()
            && !s.config_watch.syncing()
            && s.apps_watch.idle()
    });

    h.state.fsjobs.refuse_threads = true;
    std::fs::write(desk.join("b.txt"), "").unwrap();
    h.state.rescan_desktop();
    let entry = "[Desktop Entry]\nType=Application\nName=Fresh\nExec=true\n";
    std::fs::write(apps.join("fresh.desktop"), entry).unwrap();
    std::fs::write(&config, "[window_snapping]\ndistance = 15\n").unwrap();
    h.until("the changes ask for threads", |s| {
        s.config_watch.syncing() && !s.apps_watch.idle()
    });
    let fresh = "fresh.desktop".parse().unwrap();
    assert!(!shown(&h.state, "b.txt") && h.state.app_file(&fresh).is_none());

    h.state.fsjobs.refuse_threads = false;
    h.until("the desktop, the programs and the settings", |s| {
        shown(s, "b.txt") && s.app_file(&fresh).is_some() && s.config.window_snapping.distance == 15
    });
}

#[test]
fn escape_ends_a_marquee_and_brings_back_the_selection_the_press_cleared() {
    use reprisekit::selection::Mods;
    let (mut h, desk) = desktop_in("desktop-marquee-escape", &["b.txt", "c.txt", "d.txt"]);
    let set = BTreeSet::from([icon(&h, "b.txt"), icon(&h, "c.txt")]);
    h.state.desktop.as_mut().unwrap().selection.set = set;
    h.state.desktop_press(None, (900, 600), 0, Mods::default());
    h.state.interaction = crate::input::Interaction::Marquee;
    let cell = h.state.desktop.as_ref().unwrap().cells[icon(&h, "d.txt")];
    let (x, y) = (cell.x + cell.width / 2, cell.y + cell.height / 4);
    h.state.drag_marquee(f64::from(x), f64::from(y));
    assert_eq!(picked_names(&h), ["d.txt"]);
    land_first(&mut h, &desk, "a.txt");
    const KEY_ESC: u32 = 1;
    h.key(KEY_ESC, true);
    h.key(KEY_ESC, false);
    assert_eq!(picked_names(&h), ["b.txt", "c.txt"]);
    h.state.drag_marquee(f64::from(x), f64::from(y));
    assert_eq!(picked_names(&h), ["b.txt", "c.txt"], "the box is gone");
}

#[test]
fn an_arrow_key_after_a_click_on_the_empty_desktop_goes_on_from_the_last_icon() {
    use reprisekit::selection::Mods;
    let (mut h, _) = desktop_in("desktop-empty-click", &["a.txt", "b.txt", "c.txt"]);
    let b = icon(&h, "b.txt");
    h.state.select_icon(Some(b));
    h.state.desktop_press(None, (900, 600), 0, Mods::default());
    h.state.end_marquee();
    assert_eq!(picked_names(&h), Vec::<String>::new());
    const KEY_DOWN: u32 = 108;
    h.key(KEY_DOWN, true);
    h.key(KEY_DOWN, false);
    assert_eq!(picked_names(&h), ["c.txt"]);
}

#[test]
fn a_place_a_picture_and_the_templates_on_a_stopped_mount_leave_the_icons_on_the_desktop() {
    if !crate::harness::in_child_with_mounts(
        "desktopview::tests::a_place_a_picture_and_the_templates_on_a_stopped_mount_leave_the_icons_on_the_desktop",
    ) {
        return;
    }
    let drive = crate::harness::scratch().join("stopped-places");
    for dir in ["Documents", "Templates"] {
        std::fs::create_dir_all(drive.join(dir)).unwrap();
    }
    let config = reprisexdg::config_home().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let dirs = format!(
        "XDG_DOCUMENTS_DIR=\"{0}/Documents\"\nXDG_TEMPLATES_DIR=\"{0}/Templates\"\n",
        drive.display()
    );
    std::fs::write(config.join("user-dirs.dirs"), dirs).unwrap();
    let stopped = crate::harness::StoppedMount::over(&drive);
    let mut h = crate::harness::Harness::new();
    crate::fsjobs::setup(&mut h.state);
    h.state.config.system_icons = ["documents", "computer"].map(String::from).into();
    let (mut h, desk) = desktop_on(
        h,
        "desktop-stopped-places",
        &["a.txt"],
        BTreeMap::new(),
        |_| {},
    );
    let shown = |s: &crate::compositor::State, name: &str| {
        (s.desktop.as_ref()).is_some_and(|v| v.entries.iter().any(|e| e.name == name))
    };
    h.until("the icons beside a silent Documents", |s| shown(s, "a.txt"));
    let documents = |s: &crate::compositor::State| {
        let view = s.desktop.as_ref().unwrap();
        (view.entries.iter()).any(|e| e.path.ends_with("Documents") && e.is_dir)
    };
    assert!(documents(&h.state), "a place that did not answer opens");

    for name in ["b", "c"] {
        let icon = drive.join(format!("{name}.png"));
        let launcher = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=true\nIcon={}\n",
            icon.display()
        );
        let file = format!("{name}.desktop");
        reprisefs::apps::write_launcher(&desk.join(&file), &launcher).unwrap();
        h.state.rescan_desktop();
        h.until("a launcher whose picture is silent", |s| shown(s, &file));
        let view = h.state.desktop.as_ref().unwrap();
        assert_eq!(
            view.entries[self::icon(&h, &file)].icon,
            icon.to_str().unwrap()
        );
    }
    assert_eq!(h.state.desktop.as_ref().unwrap().place_stats.len(), 1);
    drop(stopped);
}

#[test]
fn a_picture_that_answers_late_draws_then_and_the_one_shown_stays_until_it_does() {
    let (mut h, desk) = {
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        desktop_on(
            h,
            "desktop-late-picture",
            &["a.txt"],
            BTreeMap::new(),
            |_| {},
        )
    };
    let shown = |s: &crate::compositor::State, name: &str| {
        (s.desktop.as_ref()).is_some_and(|v| v.entries.iter().any(|e| e.name == name))
    };
    // One under way still has the reader it started with.
    h.until("the first reads", |s| {
        shown(s, "a.txt") && !s.desktop.as_ref().unwrap().scanning
    });
    let reads = iconfiles::IconReads::new(Duration::from_millis(50), |file, px| {
        while !file.with_extension("go").exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
        reprisekit::icontheme::decode_file(file, px, 1)
    });
    h.state.desktop.as_mut().unwrap().icon_reads = std::sync::Arc::new(reads);
    let picture = crate::harness::scratch().join("late-picture.png");
    let answers = picture.with_extension("go");
    let paint = |rgb: [u8; 3]| {
        let [r, g, b] = rgb;
        let filled = image::RgbaImage::from_pixel(64, 64, image::Rgba([r, g, b, 0xff]));
        filled.save(&picture).unwrap();
    };
    let wears = |s: &crate::compositor::State, colour: u32| {
        let view = s.desktop.as_ref().unwrap();
        let Some(i) = view.entries.iter().position(|e| e.name == "l.desktop") else {
            return false;
        };
        let cell = s.scene.buffer_canvas(view.nodes[i]).expect("a drawn cell");
        cell.contains(&colour)
    };
    let (green, red) = (0xff20_a040, 0xffc0_2020);
    paint([0x20, 0xa0, 0x40]);
    let launcher = format!(
        "[Desktop Entry]\nType=Application\nName=l\nExec=true\nIcon={}\n",
        picture.display()
    );
    reprisefs::apps::write_launcher(&desk.join("l.desktop"), &launcher).unwrap();
    h.state.rescan_desktop();
    h.until("the launcher", |s| shown(s, "l.desktop"));
    assert!(!wears(&h.state, green), "its picture is still out");
    std::fs::write(&answers, "").unwrap();
    h.until("the late picture", |s| wears(s, green));

    std::fs::remove_file(&answers).unwrap();
    paint([0xc0, 0x20, 0x20]);
    for name in ["b.txt", "c.txt"] {
        std::fs::write(desk.join(name), "").unwrap();
        h.state.rescan_desktop();
        h.until("a read while the picture is out", |s| shown(s, name));
        assert!(wears(&h.state, green), "{name}: the picture stays");
    }
    std::fs::write(&answers, "").unwrap();
    h.until("the new picture", |s| wears(s, red));
}

#[test]
fn a_file_shows_while_others_keep_arriving() {
    let (mut h, desk) = desktop_on(
        crate::harness::Harness::new(),
        "desktop-stream",
        &["first.txt"],
        BTreeMap::new(),
        |_| {},
    );
    crate::fsjobs::setup(&mut h.state);
    let shown = |s: &crate::compositor::State| {
        s.desktop
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .any(|e| e.name == "early.txt")
    };
    std::fs::write(desk.join("early.txt"), "").unwrap();
    let began = std::time::Instant::now();
    while !shown(&h.state) {
        assert!(
            began.elapsed() < crate::harness::HANG / 2,
            "held back by the later changes"
        );
        h.state.settle_rescan();
        h.run_for(20);
    }
}

#[test]
fn a_start_the_file_menus_and_the_security_page_never_wait_on_a_stopped_folder_of_path() {
    if !crate::harness::in_child_with_mounts(
        "desktopview::tests::a_start_the_file_menus_and_the_security_page_never_wait_on_a_stopped_folder_of_path",
    ) {
        return;
    }
    let harness = crate::harness::Harness::new();
    let (mut h, desk) = desktop_on(
        harness,
        "desktop-stopped-path",
        &["a.txt"],
        BTreeMap::new(),
        |_| {},
    );
    crate::fsjobs::setup(&mut h.state);
    let bin = crate::harness::scratch().join("stopped-bin");
    std::fs::create_dir_all(&bin).unwrap();
    let path = std::env::var_os("PATH").unwrap();
    let dirs = std::iter::once(bin.clone()).chain(std::env::split_paths(&path));
    // SAFETY: the child runs this test alone, before any thread of it reads the environment.
    unsafe { std::env::set_var("PATH", std::env::join_paths(dirs).unwrap()) };
    let stopped = crate::harness::StoppedMount::over(&bin);
    h.state.spawn_argv_activated(&["true"]);
    assert!(h.state.icon_menu_rows(icon(&h, "a.txt")).is_some());
    let file = desk.join("a.txt");
    let facts = crate::desktop::FileFacts::plain(&file);
    assert!(!h.state.file_menu_rows(&file, &facts).0.is_empty());
    crate::securityview::open(&mut h.state);
    assert!(h.state.security.is_open());
    drop(stopped);
}

/// An unselected label, on a clear canvas, stays grey either way.
#[test]
fn the_rename_box_draws_per_subpixel_once_its_outputs_target_has_an_order() {
    use reprisekit::raster::{Order, Subpixel};
    let toml = "[fonts]\nfamily = [\"DejaVu Sans\"]\nantialias = true\n";
    let config = crate::config::Config::parse(toml).expect("the config");
    let (mut h, _) = desktop_on(
        crate::harness::Harness::with_config(config),
        "desktop-rename-subpixel",
        &["a.txt", "b.txt"],
        BTreeMap::new(),
        |h| {
            let out = h.state.scene.outputs()[0].clone();
            crate::output::set_panel_order(&out, Order::Rgb);
        },
    );
    let (a, b) = (icon(&h, "a.txt"), icon(&h, "b.txt"));
    h.state.begin_rename(a);
    let view = h.state.desktop.as_mut().unwrap();
    let edit = &mut view.rename.as_mut().unwrap().1;
    edit.place(edit.text().len(), false);
    h.state.relayout_desktop();
    // The rename box's inside, past its border, and the whole of b's cell.
    let drawn = |h: &crate::harness::Harness| {
        let view = h.state.desktop.as_ref().unwrap();
        let pixels = |i: usize| {
            let node = view.nodes[i];
            let e = h.state.scene.extents(node).expect("the cell's extents");
            let canvas = h
                .state
                .scene
                .buffer_canvas(node)
                .expect("the cell's canvas");
            (e, canvas)
        };
        let (e, canvas) = pixels(a);
        let r = h.state.rename_box().expect("the rename box").rect();
        let inside: Vec<u32> = ((r.y + 2)..(r.bottom() - 2))
            .flat_map(|y| ((r.x + 2)..(r.right() - 2)).map(move |x| (x, y)))
            .map(|(x, y)| canvas[((y - e.loc.y) * e.size.w + x - e.loc.x) as usize])
            .collect();
        (inside, pixels(b).1)
    };
    // The box is white with black text: any pixel whose channels differ is a subpixel fringe.
    let coloured = |px: &[u32]| {
        (px.iter()).any(|p| {
            let (r, g, b) = ((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff);
            r != g || g != b
        })
    };
    let (grey, label) = drawn(&h);
    assert!(!coloured(&grey), "the rename box is grey with subpixel off");
    h.state.config.subpixel = Subpixel::Rgb;
    h.state.update_layout();
    let (fringed, unselected) = drawn(&h);
    assert!(
        coloured(&fringed),
        "the rename box draws per subpixel once its output's target has an order"
    );
    assert_eq!(unselected, label, "an unselected label stays grey");
}

#[test]
fn the_menu_key_opens_an_icons_menu_and_the_desktops_with_the_first_row_lit() {
    let (mut h, _) = desktop_in("desktop-key-menu", &["diary.txt"]);
    let diary = (h.state.desktop.as_ref().unwrap().entries.iter())
        .position(|e| e.name == "diary.txt")
        .unwrap();
    let lit = |h: &crate::harness::Harness| {
        let m = &h.state.menus[0];
        m.hovered.map(|i| match &m.items[i] {
            MenuItem::Entry { label, .. } => label.clone(),
            other => panic!("a lit row is an entry: {other:?}"),
        })
    };
    h.state.open_key_menu(Some(diary));
    assert_eq!(lit(&h).as_deref(), Some("Open"), "the icon's default row");
    h.state.close_menu();
    h.state.open_key_menu(None);
    let first = crate::startmenu::step_selection(
        &h.state.menus[0].items,
        None,
        1,
        crate::startmenu::KeyStops::of(&h.state.config.theme),
    );
    assert!(first.is_some());
    assert_eq!(
        h.state.menus[0].hovered, first,
        "the desktop menu's first row"
    );
    h.state.close_menu();
}
