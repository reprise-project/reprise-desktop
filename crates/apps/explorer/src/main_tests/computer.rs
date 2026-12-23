use super::*;
use crate::place::DeviceName;

/// Computer's view and its tree node read the drives scanned at the
/// last `/proc/mounts` change: neither stats the mounts again.
#[test]
fn computer_lists_the_cached_drives() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let stick = PathBuf::from("/run/media/u/STICK");
    ex.drives = vec![reprisefs::places::Drive {
        mount: stick.clone(),
        device: "/dev/sdz1".into(),
        fs: "vfat".into(),
        label: Some("STICK".into()),
        removable: true,
        optical: false,
        total: 1000,
        free: 500,
        used: 0,
        twin: false,
    }];

    ex.go(Place::Computer, &mut ctx);
    assert!(
        ex.items.iter().any(|it| it.path == stick),
        "Computer lists /run/media/u/STICK"
    );
    ex.fill_node(vec![0, 2], &mut ctx);
    let computer = ex.tree.node(&[0, 2]).expect("Computer's node");
    assert!(
        computer.children.iter().any(|n| n.label == "STICK"),
        "the tree lists STICK"
    );
}

#[test]
fn a_home_folder_that_answers_late_lists_computer_again_also_when_it_came_just_before() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let listed = |ex: &Explorer| ex.items.iter().any(|it| it.name == test_phone().name);
    ex.late_homes.tell();
    ex.wake(&mut ctx);
    ex.go(Place::Computer, &mut ctx);
    // Seen only by a list made again.
    ex.portable = vec![test_phone()];
    assert!(!listed(&ex));
    crate::tests::wake_until(&mut ex, &mut ctx, listed);
}

#[test]
fn the_desktop_holds_documents_home_computer_network_and_the_bin() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let kids: Vec<Place> = ex.tree.roots[0]
        .children
        .iter()
        .map(|n| ex.tree_places[n.id as usize].clone())
        .collect();
    assert_eq!(
        kids[..5],
        [
            Place::Documents,
            Place::Home,
            Place::Computer,
            Place::network(),
            Place::RecycleBin
        ]
    );
    assert!(
        kids[5..].iter().all(|p| matches!(p, Place::Folder(_))),
        "the rest are the Desktop folder's subfolders: {kids:?}"
    );
    let labels: Vec<&str> = ex.tree.roots[0].children[..5]
        .iter()
        .map(|n| n.label.as_str())
        .collect();
    let home = reprisefs::places::home_label();
    assert_eq!(
        labels,
        [
            "Documents",
            home.as_str(),
            "Computer",
            "Network",
            "Recycle Bin"
        ]
    );

    let drop: Vec<&Place> = ex
        .address_places
        .iter()
        .filter(|p| !matches!(p, Place::Folder(_)))
        .collect();
    assert_eq!(
        drop,
        [
            &Place::Desktop,
            &Place::Documents,
            &Place::Home,
            &Place::Computer,
            &Place::network(),
            &Place::RecycleBin
        ]
    );
}

#[test]
fn computer_sorts_within_its_groups() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let drive = |mount: &str, label: &str, removable: bool| reprisefs::places::Drive {
        mount: PathBuf::from(mount),
        device: "/dev/sdz1".into(),
        fs: "ext4".into(),
        label: Some(label.into()),
        removable,
        optical: false,
        total: 1000,
        free: 500,
        used: 0,
        twin: false,
    };
    ex.drives = vec![
        drive("/run/media/u/STICK", "AAA", true),
        drive("/", "AAB", false),
    ];
    ex.sv.sort = Some((0, true));

    ex.go(Place::Computer, &mut ctx);
    let first_of = |title: &str| {
        let g = ex.sv.groups.iter().find(|g| g.title == title);
        g.map(|g| ex.items[g.first].path.clone())
    };
    assert_eq!(
        first_of("Files Stored on This Computer"),
        std::env::var_os("HOME").map(PathBuf::from),
        "the documents folder heads Files Stored on This Computer"
    );
    assert_eq!(
        first_of("Hard Disk Drives"),
        Some(PathBuf::from("/")),
        "/ heads Hard Disk Drives"
    );
    assert_eq!(
        first_of("Devices with Removable Storage"),
        Some(PathBuf::from("/run/media/u/STICK")),
        "the stick heads Devices with Removable Storage"
    );
}

#[test]
fn computer_gains_and_loses_a_locked_stick_as_udisks_reports_it() {
    use reprisefs::udisks::{Disk, Snapshot, Volume};
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    let stick = PathBuf::from("/dev/sdx");
    let listed = |ex: &Explorer| ex.items.iter().any(|it| it.path == stick);
    let plugged = Snapshot {
        filesystems: Vec::new(),
        disks: vec![Disk {
            path: "/drives/stick".into(),
            removable: true,
            ..Default::default()
        }],
        volumes: vec![Volume {
            path: "/block/sdx".into(),
            device: "/dev/sdx".into(),
            disk: Some("/drives/stick".into()),
            label: Some("VAULT".into()),
            fs_type: "crypto_LUKS".into(),
            encrypted: true,
            ..Default::default()
        }],
    };

    let reply = ex.volumes_changed(plugged.clone(), &mut ctx);
    assert!(reply.redraw);
    assert!(listed(&ex), "the locked stick is listed once plugged in");

    let reply = ex.volumes_changed(plugged, &mut ctx);
    assert_eq!(
        reply,
        Reply::none(),
        "an unchanged snapshot re-lists nothing"
    );

    ex.volumes_changed(Snapshot::default(), &mut ctx);
    assert!(!listed(&ex), "the stick's row goes once it is pulled out");
}

#[test]
fn a_udisks_snapshot_that_lands_after_the_drive_scan_marks_its_mounted_stick_removable() {
    use reprisefs::udisks::{Disk, Snapshot, Volume};
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.drives = vec![reprisefs::places::Drive {
        mount: "/run/media/u/STICK".into(),
        device: "/dev/sdz1".into(),
        fs: "vfat".into(),
        label: Some("STICK".into()),
        removable: false,
        optical: false,
        total: 1000,
        free: 500,
        used: 0,
        twin: false,
    }];
    let snap = Snapshot {
        filesystems: Vec::new(),
        disks: vec![Disk {
            path: "/drives/stick".into(),
            removable: true,
            ..Default::default()
        }],
        volumes: vec![Volume {
            path: "/block/sdz1".into(),
            device: "/dev/sdz1".into(),
            disk: Some("/drives/stick".into()),
            mounts: vec!["/run/media/u/STICK".into()],
            ..Default::default()
        }],
    };

    ex.volumes_changed(snap, &mut ctx);
    assert!(ex.drives[0].removable, "/dev/sdz1 is marked removable");
}

/// A UDisks2 that never answers GetManagedObjects: Computer still lists at once, since the
/// window reads UDisks2 only through `follow_volumes`' thread.
#[test]
fn computer_lists_while_udisks_does_not_answer() {
    // A listing that waited on UDisks2 would take this long, so a loaded host stays well inside it.
    const UNANSWERED: std::time::Duration = std::time::Duration::from_secs(30);

    struct Silent;
    #[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
    impl Silent {
        async fn get_managed_objects(&self) -> u32 {
            std::future::pending().await
        }
    }

    let Some(bus) = reprisebus::testbus::bus() else {
        return;
    };
    let address = bus.1.as_str();
    let (_service, client) = zbus::block_on(async {
        let service = zbus::connection::Builder::address(address)
            .name("org.freedesktop.UDisks2")
            .serve_at("/org/freedesktop/UDisks2", Silent)
            .build()
            .await
            .expect("the service");
        let client = zbus::connection::Builder::address(address)
            .method_timeout(UNANSWERED)
            .build()
            .await
            .expect("the client");
        (service, client)
    });
    let udisks = reprisefs::udisks::Udisks::on(client);
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let start = std::time::Instant::now();
    let mut ex = Explorer::with_settings(
        Place::Folder(dir.path().to_path_buf()),
        Settings::default(),
        Vec::new().into(),
        Some(udisks),
        &mut ctx,
    );
    ex.mounts_seen.clear();
    ex.go(Place::Computer, &mut ctx);
    let took = start.elapsed();
    drop(bus);
    assert!(
        took < UNANSWERED / 2,
        "Computer lists without waiting out the call, took {took:?}"
    );
}

#[test]
fn computer_and_the_folders_tree_gain_and_lose_a_mounted_disk_image() {
    use reprisefs::udisks::{Image, Snapshot, Volume};
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    let mount = PathBuf::from("/run/media/u/DEBIAN_13");
    let mounted = Snapshot {
        filesystems: Vec::new(),
        disks: vec![],
        volumes: vec![Volume {
            path: "/block/loop0".into(),
            device: "/dev/loop0".into(),
            label: Some("DEBIAN_13".into()),
            fs_type: "iso9660".into(),
            filesystem: true,
            mounts: vec![mount.clone()],
            image: Some(Image {
                file: "/home/u/debian.iso".into(),
                loop_path: "/block/loop0".into(),
            }),
            ..Default::default()
        }],
    };
    let listed = |ex: &Explorer| {
        ex.items
            .iter()
            .any(|it| it.path == mount && it.drive.is_some())
    };

    ex.volumes_changed(mounted, &mut ctx);
    assert!(listed(&ex), "the image is a drive row in Computer");
    assert!(
        ex.drive_mounts.contains(&mount),
        "and under Computer in the tree"
    );

    ex.volumes_changed(Snapshot::default(), &mut ctx);
    assert!(!listed(&ex), "ejected, its row goes");
    assert!(!ex.drive_mounts.contains(&mount));
}

/// The places under the Folders tree's Computer node, each but Home (walked to through the
/// Desktop) and an unmounted volume's device (which mounts instead) checked to be the node the
/// tree walks to for its place.
fn computer_nodes(ex: &Explorer) -> Vec<Place> {
    let at = ex.tree_path_of(&Place::Computer).expect("a Computer node");
    let node = ex.tree.node(&at).expect("the Computer node");
    (node.children.iter().enumerate())
        .map(|(i, n)| {
            let place = ex.tree_places[n.id as usize].clone();
            let mut path = at.clone();
            path.push(i);
            let device = (place.path()).is_some_and(|p| p.starts_with("/dev"));
            if place != Place::Home && !device {
                assert_eq!(
                    ex.tree_path_of(&place),
                    Some(path),
                    "{place:?} under Computer is where the tree walks to it"
                );
            }
            place
        })
        .collect()
}

/// A phone plugged in but not mounted has a node under Computer, named as the view names it.
/// The node has no folder to copy, delete or pin, and opening it mounts the phone.
#[test]
fn a_phone_not_mounted_has_a_node_under_computer_that_mounts_on_opening() {
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    ex.portable = vec![reprisefs::portable::Device {
        name: "Pixel 7".into(),
        kind: reprisefs::places::Gadget::Phone,
        uri: "mtp://Google_Pixel_7_2A0F/".into(),
        mount: None,
    }];
    ex.refresh(&mut ctx);
    ex.refill_tree_node(&Place::Computer, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    let address = Place::Device {
        uri: "mtp://Google_Pixel_7_2A0F/".into(),
        name: DeviceName("Pixel 7".into()),
    };
    let at = ex.tree_path_of(&Place::Computer).expect("a Computer node");
    let i = (computer_nodes(&ex).iter())
        .position(|p| *p == address)
        .expect("the phone's node");
    let node = ex.tree.node(&at).expect("the Computer node");
    let labels: Vec<&str> = node.children.iter().map(|n| n.label.as_str()).collect();
    let rows: Vec<&str> = ex.items.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(labels, rows);
    assert_eq!(labels[i], "Pixel 7");
    assert!(
        !node.children[i].has_children,
        "nothing to list till it mounts"
    );

    ex.tree.selected = Some([at.as_slice(), &[i]].concat());
    assert_eq!(ex.node_folder(), None, "the phone's node is no folder");
    assert_eq!(ex.node_pin_dir(), None, "nor one to pin");
    assert!(
        matches!(ex.unmounted_at(&address), Some(crate::Unmounted::Device(d)) if d.name == "Pixel 7"),
        "opening it mounts the phone"
    );
}

/// A phone's node opened once the phone is mounted opens its mount; opened once it is unplugged,
/// the node goes from Computer's and the tree picks the folder shown again.
#[test]
fn a_phone_node_opened_after_a_mount_opens_it_and_after_an_unplug_goes() {
    let gvfs = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir");
    let at = gvfs.path().join("mtp:host=Google_Pixel_7_2A0F");
    std::fs::create_dir_all(at.join("Internal shared storage")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    ex.portable = vec![reprisefs::portable::Device {
        name: "Pixel 7".into(),
        kind: reprisefs::places::Gadget::Phone,
        uri: "mtp://Google_Pixel_7_2A0F/".into(),
        mount: None,
    }];
    ex.refresh(&mut ctx);
    ex.refill_tree_node(&Place::Computer, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    let node = Place::Device {
        uri: "mtp://Google_Pixel_7_2A0F/".into(),
        name: DeviceName("Pixel 7".into()),
    };
    assert!(computer_nodes(&ex).contains(&node));

    ex.shares.shares = vec![reprisefs::netshare::Share {
        name: "Pixel 7".into(),
        icon: "phone".into(),
        path: at.clone(),
        backend: "mtp".into(),
        host: "Google_Pixel_7_2A0F".into(),
    }];
    ex.go(node.clone(), &mut ctx);
    let mounted = Place::Folder(at.clone());
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.place == mounted && ex.filling.is_empty()
    });

    ex.shares.shares.clear();
    ex.portable.clear();
    // A click picks the node as it opens it.
    ex.tree.selected = ex.tree_path_of(&node);
    ex.go(node.clone(), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.filling.is_empty() && !computer_nodes(ex).contains(&node)
    });
    assert_eq!(ex.place, mounted, "the view stays");
    assert_eq!(
        ex.tree.selected,
        ex.tree_path_of(&mounted),
        "the tree picks the folder the view shows"
    );
}

/// A phone gvfs just mounted opens before gvfs lists its mount: the tree waits under Computer
/// and never walks Local Disk's folders down to the mount.
#[test]
fn a_phone_just_mounted_is_not_walked_to_through_local_disk() {
    let gvfs = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir");
    let at = gvfs.path().join("mtp:host=Google_Pixel_7_2A0F");
    std::fs::create_dir_all(at.join("Internal shared storage")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    let here = Place::Folder(at.clone());
    ex.open_mounted(at.clone(), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.place == here && ex.filling.is_empty()
    });
    let picked = (ex.tree.selected.as_ref()).and_then(|p| ex.place_of(p));
    assert_eq!(
        picked,
        Some(Place::Computer),
        "the tree waits under Computer"
    );
    assert_eq!(
        ex.tree_path_of(&Place::Folder(gvfs.path().to_path_buf())),
        None,
        "the folder holding the mount is not walked to"
    );
}

/// UDisks reporting a CD in its drive, not mounted, as `/dev/sr0`.
fn unmounted_cd() -> reprisefs::udisks::Snapshot {
    use reprisefs::udisks::{Disk, Snapshot, Volume};
    Snapshot {
        filesystems: Vec::new(),
        disks: vec![Disk {
            path: "/drives/cd".into(),
            removable: true,
            optical: true,
            ..Default::default()
        }],
        volumes: vec![Volume {
            path: "/block/sr0".into(),
            device: "/dev/sr0".into(),
            disk: Some("/drives/cd".into()),
            label: Some("COS_202608".into()),
            fs_type: "iso9660".into(),
            filesystem: true,
            ..Default::default()
        }],
    }
}

/// The Folders tree's Computer node holds the rows Computer's view lists, with the view's names:
/// Home, the drives and an unmounted CD, whose node mounts the CD instead of listing its device.
#[test]
fn computers_tree_node_lists_home_the_drives_and_an_unmounted_cd_as_the_view_does() {
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    ex.volumes_changed(unmounted_cd(), &mut ctx);
    let at = ex.tree_path_of(&Place::Computer).expect("a Computer node");
    let node = ex.tree.node(&at).expect("the Computer node");
    let labels: Vec<&str> = node.children.iter().map(|n| n.label.as_str()).collect();
    let rows: Vec<&str> = ex.items.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(labels, rows);
    assert!(rows.contains(&"COS_202608 (/dev/sr0)"), "{rows:?}");
    let sr0 = Place::Folder(PathBuf::from("/dev/sr0"));
    assert_eq!(computer_nodes(&ex)[0], Place::Home);
    assert!(computer_nodes(&ex).contains(&sr0));

    let mut cd = at.clone();
    cd.push(
        computer_nodes(&ex)
            .iter()
            .position(|p| *p == sr0)
            .expect("the CD's node"),
    );
    ex.tree.selected = Some(cd);
    assert_eq!(
        ex.node_folder(),
        None,
        "the CD's node is no folder to copy or delete"
    );
    assert_eq!(ex.node_pin_dir(), None, "nor to pin");

    ex.go(sr0, &mut ctx);
    assert_eq!(
        ex.place,
        Place::Computer,
        "the device is mounted, never listed"
    );
}

/// A folder's node picked in the tree opens as the view goes there, though the walk to the
/// folder would reach its other node first.
#[test]
fn a_folder_picked_in_the_tree_opens_as_the_view_goes_there() {
    // A temp dir's default name is hidden, and the tree leaves it out.
    let dir = (tempfile::Builder::new().prefix("tree"))
        .tempdir()
        .expect("a temp dir");
    let mut ctx = test_ctx();
    let (mut ex, sub, first, twin) = super::listing::twin_nodes(dir.path(), &mut ctx);
    ex.tree.selected = Some(twin.clone());
    ex.go(sub, &mut ctx);
    assert_eq!(
        ex.tree.selected,
        Some(twin.clone()),
        "the picked node stays picked"
    );
    assert!(
        ex.tree.node(&twin).is_some_and(|n| n.expanded),
        "it is open"
    );
    assert_eq!(super::listing::kids(&ex, &twin), ["inner"]);
    assert!(
        ex.tree.node(&first).is_some_and(|n| !n.expanded),
        "the walk's node stays shut"
    );
}

/// The tree focused on an unmounted drive's node, arrowed onto without opening it: the file keys
/// act on that node, which is no folder, and leave the view's selected file alone; Alt+Enter opens
/// the drive's sheet.
#[test]
fn file_keys_on_an_unmounted_drives_node_leave_the_views_selection_alone() {
    use reprisekit::textedit::keysym;
    let dir = (tempfile::Builder::new().prefix("tree"))
        .tempdir()
        .expect("a temp dir");
    let a = dir.path().join("a.txt");
    std::fs::write(&a, "x").expect("write");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    ex.volumes_changed(unmounted_cd(), &mut ctx);
    let sr0 = Place::Folder(PathBuf::from("/dev/sr0"));
    let computer = ex.tree_path_of(&Place::Computer).expect("a Computer node");
    let cd = (computer_nodes(&ex).iter())
        .position(|p| *p == sr0)
        .expect("the CD's node");
    ex.tree.selected = Some([computer.as_slice(), &[cd]].concat());
    ex.focus = Focus::Tree;
    let windows = ex.children().len();
    let with = |sym, ctrl, alt| {
        let mut k = key_in(sym);
        k.mods = repriseapp::Mods {
            ctrl,
            shift: false,
            alt,
        };
        k
    };
    for k in [
        key_in(keysym::DELETE),
        key_in(keysym::F2),
        with('x' as u32, true, false),
    ] {
        ex.key(k, &mut ctx);
        assert!(ex.dialog().is_none(), "nothing asks");
        assert!(ex.sv.edit.is_none(), "no rename box");
        assert_eq!(ex.children().len(), windows, "no window opens");
    }
    ex.key(with(keysym::RETURN, false, true), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
    let sheet = ex.props.as_ref().and_then(|p| p.volume.as_ref());
    assert_eq!(sheet.map(|v| v.device.as_str()), Some("/dev/sr0"));
    assert!(a.exists(), "a.txt stays");
    assert_eq!(ex.place, here);
}

/// The tree focused on an unmounted drive's node: Ctrl+A and Organize's Select All both select the
/// files in the view, which takes the keyboard.
#[test]
fn select_all_on_an_unmounted_drives_node_selects_in_the_view_by_key_and_by_menu() {
    use crate::commands::Command;
    use crate::menus;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.volumes_changed(unmounted_cd(), &mut ctx);
    let sr0 = Place::Folder(PathBuf::from("/dev/sr0"));
    let mut cd = ex.tree_path_of(&Place::Computer).expect("a Computer node");
    let at = computer_nodes(&ex).iter().position(|p| *p == sr0);
    cd.push(at.expect("the CD's node"));
    for by_menu in [false, true] {
        ex.sv.selection.clear();
        ex.tree.selected = Some(cd.clone());
        ex.focus = Focus::Tree;
        if by_menu {
            let m = menus::organize_menu(&ex.bar_menu_state(), &menus::no_glyphs);
            let row = (0..m.items().len()).find(|&i| m.command(&[i]) == Command::SelectAll);
            ex.run(m.command(&[row.expect("a Select All row")]), &mut ctx);
        } else {
            let mut k = key_in('a' as u32);
            k.mods.ctrl = true;
            ex.key(k, &mut ctx);
        }
        assert_eq!(ex.sv.selection.set.len(), 1, "by menu: {by_menu}");
        assert_eq!(ex.focus, Focus::View, "by menu: {by_menu}");
    }
}

#[test]
fn a_drive_not_mounted_among_several_picked_is_named_as_left_out() {
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    ex.volumes_changed(unmounted_cd(), &mut ctx);
    ex.folders.new_window = false;
    let cd = ex.index_of(Path::new("/dev/sr0")).expect("the CD's row");
    let home = (ex.items.iter())
        .position(|it| Place::from_path(&it.path) == Place::Home)
        .expect("Home's row");
    ex.sv.selection.set = [home, cd].into();
    ex.open_selected(&mut ctx);
    let tabs: Vec<_> = ex.tabs.list.iter().skip(1).map(|t| &t.place).collect();
    assert_eq!(tabs, [&Place::Home]);
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("a box is up");
    };
    let want = format!(
        "{} is not mounted, so it was not opened.",
        ex.items[cd].label()
    );
    assert!(text.to_string().starts_with(&want), "{text}");
}

/// Enter in the tree opens the selected node.
#[test]
fn enter_in_the_tree_opens_the_selected_node() {
    use reprisekit::textedit::keysym;
    let dir = (tempfile::Builder::new().prefix("tree"))
        .tempdir()
        .expect("a temp dir");
    std::fs::create_dir(dir.path().join("a")).expect("mkdir a");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let a = Place::Folder(dir.path().join("a"));
    ex.tree.selected = Some(ex.tree_path_of(&a).expect("a's node"));
    ex.focus = Focus::Tree;
    ex.key(key_in(keysym::RETURN), &mut ctx);
    assert_eq!(ex.place, a);
}

#[test]
fn a_name_typed_in_the_tree_opens_the_folder_it_starts() {
    let dir = (tempfile::Builder::new().prefix("tree"))
        .tempdir()
        .expect("a temp dir");
    for name in ["Archive", "Forr\u{e1}s 2", "Forr\u{e1}s MIX"] {
        std::fs::create_dir(dir.path().join(name)).expect("mkdir");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let shown = ex.tree_path_of(&ex.place).expect("the folder's node");
    ex.tree.node_mut(&shown).unwrap().expanded = true;
    ex.focus = Focus::Tree;
    for c in "forras m".chars() {
        ex.key(super::listing::typed(c, false), &mut ctx);
    }
    let mix = Place::Folder(dir.path().join("Forr\u{e1}s MIX"));
    assert_eq!(ex.place, mix);
    assert_eq!(ex.focus, Focus::Tree);
    ex.key(super::listing::typed('a', true), &mut ctx);
    assert_eq!(ex.place, mix, "Ctrl+A is no letter");
}

/// Home picked under Computer stays picked there, though the tree walks to Home through the
/// Desktop.
#[test]
fn home_picked_under_computer_in_the_tree_stays_picked_there() {
    let home = std::env::var_os("HOME").expect("the test session's HOME");
    let sub = tempfile::Builder::new()
        .prefix("tree")
        .tempdir_in(home)
        .expect("a folder in HOME");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    let mut home = ex.tree_path_of(&Place::Computer).expect("a Computer node");
    home.push(0);
    assert_eq!(ex.place_of(&home), Some(Place::Home));
    ex.tree.selected = Some(home.clone());
    ex.go(Place::Home, &mut ctx);
    assert_eq!(ex.place, Place::Home);
    assert_eq!(ex.tree.selected, Some(home.clone()));

    let inner = Place::Folder(sub.path().to_path_buf());
    let count = ex.tree.node(&home).expect("Home's node").children.len();
    let below = (0..count)
        .map(|i| [home.as_slice(), &[i]].concat())
        .find(|p| ex.place_of(p).as_ref() == Some(&inner))
        .expect("the folder's node under Computer's Home");
    ex.tree.selected = Some(below);
    ex.go(inner, &mut ctx);
    ex.run(Command::Back, &mut ctx);
    assert_eq!(ex.place, Place::Home);
    assert_eq!(
        ex.tree.selected,
        Some(home),
        "Back to Home stays under Computer"
    );
}

#[test]
fn computer_in_the_folders_tree_holds_home_and_the_drives_across_an_image_mount_and_eject() {
    use reprisefs::udisks::{Image, Snapshot, Volume};
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    let drives: Vec<Place> = std::iter::once(Place::Home)
        .chain((ex.drives.iter()).map(|d| Place::Folder(d.mount.clone())))
        .collect();
    assert_eq!(computer_nodes(&ex), drives);

    let mount = PathBuf::from("/run/media/u/TESTISO");
    let mounted = Snapshot {
        filesystems: Vec::new(),
        disks: vec![],
        volumes: vec![Volume {
            path: "/block/loop0".into(),
            device: "/dev/loop0".into(),
            label: Some("TESTISO".into()),
            fs_type: "iso9660".into(),
            filesystem: true,
            mounts: vec![mount.clone()],
            image: Some(Image {
                file: "/home/u/test.iso".into(),
                loop_path: "/block/loop0".into(),
            }),
            ..Default::default()
        }],
    };
    ex.volumes_changed(mounted, &mut ctx);
    let with_image: Vec<Place> = (drives.iter().cloned())
        .chain([Place::Folder(mount)])
        .collect();
    assert_eq!(computer_nodes(&ex), with_image);

    ex.volumes_changed(Snapshot::default(), &mut ctx);
    assert_eq!(
        computer_nodes(&ex),
        drives,
        "ejected, Home and the drives stay"
    );
}

#[test]
fn computer_in_the_folders_tree_holds_home_and_the_drives_across_a_stick_mount_and_removal() {
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    let before = ex.drives.clone();
    let stick = PathBuf::from("/run/media/u/STICK");
    let mut plugged = before.clone();
    plugged.push(reprisefs::places::Drive {
        mount: stick,
        device: "/dev/sdb1".into(),
        fs: "vfat".into(),
        label: Some("STICK".into()),
        removable: true,
        optical: false,
        total: 1 << 30,
        free: 1 << 29,
        used: 0,
        twin: false,
    });
    let places = |ds: &[reprisefs::places::Drive]| -> Vec<Place> {
        std::iter::once(Place::Home)
            .chain(ds.iter().map(|d| Place::Folder(d.mount.clone())))
            .collect()
    };

    ex.drives_read("plugged".into(), plugged.clone(), &mut ctx);
    assert_eq!(computer_nodes(&ex), places(&plugged));

    ex.drives_read("pulled".into(), before.clone(), &mut ctx);
    assert_eq!(
        computer_nodes(&ex),
        places(&before),
        "removed, Home and the drives stay"
    );
}

#[test]
fn a_drive_mounting_keeps_the_text_typed_in_the_address() {
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    let mut plugged = ex.drives.clone();
    plugged.push(reprisefs::places::Drive {
        mount: "/run/media/u/STICK".into(),
        device: "/dev/sdb1".into(),
        fs: "vfat".into(),
        label: Some("STICK".into()),
        removable: true,
        optical: false,
        total: 1 << 30,
        free: 1 << 29,
        used: 0,
        twin: false,
    });
    ex.run(Command::AddressFocus, &mut ctx);
    for ch in "/srv".chars() {
        let utf8 = ch.to_string();
        ex.key(
            repriseapp::KeyInput {
                sym: ch as u32,
                edit: reprisekit::textedit::key_for(ch as u32, false, false, Some(&utf8)),
                utf8: Some(utf8),
                mods: repriseapp::Mods::default(),
            },
            &mut ctx,
        );
    }
    let rows = ex.address.combo.items.len();
    ex.drives_read("plugged".into(), plugged, &mut ctx);
    assert_eq!(ex.address.text(), "/srv");
    assert_eq!(ex.focus, Focus::Address);
    assert_eq!(ex.address.combo.items.len(), rows + 1, "the stick's row");

    ex.build_address(&mut ctx, false);
    assert_eq!(
        ex.address.text(),
        Place::Computer.address_in(&[]),
        "asked to reset"
    );

    ex.run(Command::AddressFocus, &mut ctx);
    ex.reset_address("Old name", None);
    ex.build_address(&mut ctx, true);
    assert_eq!(
        ex.address.text(),
        Place::Computer.address_in(&[]),
        "focused but not typed in, it follows the place"
    );
}

#[test]
fn a_drive_mounting_keeps_an_address_edit_back_at_the_place_text_and_a_paste_on_its_way() {
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    let place = ex.address.text().to_string();
    ex.run(Command::AddressFocus, &mut ctx);
    let edit = ex.address.combo.edit.as_mut().expect("the field edits");
    edit.key(reprisekit::textedit::EditKey::Home { select: false });
    edit.key(reprisekit::textedit::EditKey::Insert("x".into()));
    edit.key(reprisekit::textedit::EditKey::Backspace { word: false });
    assert_eq!(edit.text(), place);
    ex.build_address(&mut ctx, true);
    let edit = ex.address.combo.edit.as_ref().unwrap();
    assert_eq!(
        (edit.text(), edit.selection()),
        (place.as_str(), 0..0),
        "the edit stays, its caret where it was"
    );

    ex.reset_address(&place, None);
    ex.run(Command::AddressFocus, &mut ctx);
    ex.ask_paste();
    ex.build_address(&mut ctx, true);
    let _ = ex.paste_text("/srv");
    assert_eq!(ex.address.text(), "/srv", "the paste lands");
}

#[test]
fn a_drive_mounting_keeps_a_row_stepped_to_in_the_address_list() {
    use reprisekit::textedit::keysym;
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    let place = ex.address.text().to_string();
    ex.run(Command::AddressFocus, &mut ctx);
    press(&mut ex, keysym::F4, &mut ctx);
    assert!(ex.address.combo.open.is_some(), "F4 opens the list");
    press(&mut ex, keysym::DOWN, &mut ctx);
    let stepped = ex.address.text().to_string();
    assert_ne!(stepped, place, "Down shows another row's place");
    ex.build_address(&mut ctx, true);
    assert_eq!(ex.address.text(), stepped);
}

/// The drive scan stats every mount on a listing thread: on a mount that does not answer the
/// window keeps the drives it has, and takes the scan on the wake after it lands.
#[test]
fn a_drive_scan_that_answers_late_lands_on_a_later_wake() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let scanned = reprisefs::places::drives();
    ex.drives.clear();
    ex.mounts_seen.clear();

    let gate = Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.refresh(&mut ctx);
    assert!(ex.drives.is_empty(), "the drives wait for the scan");
    assert!(ex.scanning.is_some());
    ex.refresh(&mut ctx);
    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.scanning.is_none());
    assert!(
        !ex.drives.is_empty() || scanned.is_empty(),
        "the scan landed"
    );
    assert!(
        !ex.mounts_seen.is_empty(),
        "the mount table it scanned is kept"
    );
}

#[test]
fn a_link_to_a_drive_loses_its_mark_once_the_drive_is_mounted() {
    use reprisefs::udisks::{Snapshot, Volume};
    let dir = tempfile::tempdir().expect("a temp dir");
    let drive = tempfile::tempdir().expect("a temp dir");
    let photos = drive.path().join("Photos");
    std::os::unix::fs::symlink(&photos, dir.path().join("Photos")).expect("link");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    assert!(ex.items[0].broken_link);

    std::fs::create_dir(&photos).expect("mkdir");
    ex.mounts_seen.clear();
    let stick = Volume {
        device: "/dev/sdz1".into(),
        mounts: vec![drive.path().to_path_buf()],
        ..Default::default()
    };
    let snap = Snapshot {
        volumes: vec![stick],
        ..Default::default()
    };
    ex.volumes_changed(snap, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| !ex.items[0].broken_link);
    assert!(ex.items[0].is_dir);
}

/// The opening drive scan runs on a listing thread too: a window opened while a mount does not
/// answer lists its folder and takes the drives on the wake after the scan lands.
#[test]
fn the_opening_drive_scan_that_answers_late_lands_on_a_later_wake() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("one.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let scanned = reprisefs::places::drives();
    let start = Place::Folder(dir.path().to_path_buf());
    let mut ex = Explorer::unopened(
        start.clone(),
        Settings::default(),
        Vec::new().into(),
        None,
        &mut ctx,
    );

    let gate = Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.first_show(start, &mut ctx);
    assert!(ex.drives.is_empty(), "the drives wait for the scan");
    assert!(ex.scanning.is_some());
    wake_until(&mut ex, &mut ctx, |ex| ex.items.len() == 1);
    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.scanning.is_none());
    let mounts =
        |d: &[reprisefs::places::Drive]| d.iter().map(|d| d.mount.clone()).collect::<Vec<_>>();
    assert_eq!(
        mounts(&ex.drives),
        mounts(&scanned),
        "free space moves between two scans"
    );
}

fn test_phone() -> reprisefs::portable::Device {
    reprisefs::portable::Device {
        name: "Test Phone".into(),
        kind: reprisefs::places::Gadget::Phone,
        uri: "mtp://Reprise_Test_Phone/".into(),
        mount: None,
    }
}

fn phone_mount(path: PathBuf) -> reprisefs::netshare::Snapshot {
    reprisefs::netshare::Snapshot {
        gio: true,
        shares: vec![reprisefs::netshare::Share {
            name: "mtp".into(),
            icon: "multimedia-player".into(),
            path,
            backend: "mtp".into(),
            host: "Reprise_Test_Phone".into(),
        }],
    }
}

#[test]
fn a_plugged_phone_lists_in_computer_and_its_mount_takes_its_name_and_eject() {
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    let (tx, rx) = std::sync::mpsc::channel();
    ex.portable_changes = Some(rx);
    tx.send(vec![test_phone()]).unwrap();
    let row = |ex: &Explorer| ex.items.iter().position(|it| it.name == "Test Phone");
    wake_until(&mut ex, &mut ctx, |ex| row(ex).is_some());
    let i = row(&ex).unwrap();
    assert_eq!(ex.items[i].path, PathBuf::from("mtp://Reprise_Test_Phone/"));
    assert!(!ex.ejectable(i), "nothing to eject before it mounts");
    ex.sv.selection.set_only(Some(i));
    assert_eq!(ex.selected_unmounted_device(), Some(test_phone()));

    let at = PathBuf::from("/run/user/1000/gvfs/mtp:host=Reprise_Test_Phone");
    ex.shares_changed(phone_mount(at.clone()), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.items.iter().any(|it| it.path == at)
    });
    let i = ex.items.iter().position(|it| it.path == at).unwrap();
    assert_eq!(ex.items[i].name, "Test Phone");
    assert_eq!(
        ex.items.iter().filter(|it| it.name == "Test Phone").count(),
        1
    );
    assert!(ex.ejectable(i), "a mounted phone ejects");
    assert!(
        !ex.share_selected(i),
        "its menu reads Eject, not Disconnect"
    );
    assert_eq!(ex.title_of(&Place::Folder(at.clone())), "Test Phone");
    assert!(computer_nodes(&ex).contains(&Place::Folder(at)));
}

#[test]
fn a_phone_plugged_and_unplugged_while_a_folder_shows_comes_and_goes_under_computers_node() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let (tx, rx) = std::sync::mpsc::channel();
    ex.portable_changes = Some(rx);
    let node = Place::Device {
        uri: "mtp://Reprise_Test_Phone/".into(),
        name: DeviceName("Test Phone".into()),
    };
    assert!(!computer_nodes(&ex).contains(&node));

    for (plugged, devices) in [(true, vec![test_phone()]), (false, Vec::new())] {
        tx.send(devices).unwrap();
        let reply = ex.poll_portable(&mut ctx).expect("a change");
        assert!(reply.redraw, "the tree is drawn again");
        wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
        assert_eq!(computer_nodes(&ex).contains(&node), plugged);
    }
    assert_eq!(
        ex.place,
        Place::Folder(dir.path().to_path_buf()),
        "the view stays"
    );
}

#[test]
fn a_renamed_phone_keeps_its_node_under_computer_with_the_new_name() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let (tx, rx) = std::sync::mpsc::channel();
    ex.portable_changes = Some(rx);
    let mut plug = |ex: &mut Explorer, device: reprisefs::portable::Device| {
        tx.send(vec![device]).unwrap();
        ex.poll_portable(&mut ctx).expect("a change");
        wake_until(ex, &mut ctx, |ex| ex.filling.is_empty());
    };
    plug(&mut ex, test_phone());
    let node = Place::Device {
        uri: "mtp://Reprise_Test_Phone/".into(),
        name: DeviceName("Test Phone".into()),
    };
    let at = ex.tree_path_of(&node).expect("the phone's node");
    ex.tree.selected = Some(at.clone());

    let renamed = reprisefs::portable::Device {
        name: "Work Phone".into(),
        ..test_phone()
    };
    plug(&mut ex, renamed);
    assert_eq!(ex.tree.selected, Some(at.clone()), "the node stays picked");
    let n = ex.tree.node(&at).expect("the phone's node");
    assert_eq!(n.label, "Work Phone");
    assert!(
        matches!(&ex.tree_places[n.id as usize], Place::Device { name, .. } if name.0 == "Work Phone"),
        "the node's place carries the new name"
    );
}

#[test]
fn a_drive_plugged_and_pulled_while_a_folder_shows_redraws_computers_tree_node() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let sr0 = Place::Folder(PathBuf::from("/dev/sr0"));
    assert!(!computer_nodes(&ex).contains(&sr0));

    let pulled = reprisefs::udisks::Snapshot::default();
    for (plugged, snap) in [(true, unmounted_cd()), (false, pulled)] {
        let reply = ex.volumes_changed(snap, &mut ctx);
        assert!(reply.redraw, "the tree is drawn again");
        wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
        assert_eq!(computer_nodes(&ex).contains(&sr0), plugged);
    }
    assert_eq!(
        ex.place,
        Place::Folder(dir.path().to_path_buf()),
        "the view stays"
    );
}

/// gvfs's folder is its own FUSE mount, which no folder watch sees change, so it is listed again
/// when a share in it comes or goes. Nothing wakes here, so only that relisting can show it.
#[test]
fn the_folder_shown_lists_a_share_in_it_as_it_mounts_and_unmounts() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let at = dir.path().join("sftp:host=nas,user=u");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let listed = |ex: &Explorer| ex.items.iter().any(|it| it.path == at);
    assert!(!listed(&ex));

    std::fs::create_dir(&at).expect("the share's folder");
    ex.shares_changed(phone_mount(at.clone()), &mut ctx);
    assert!(listed(&ex), "the share's folder is listed once it mounts");

    std::fs::remove_dir(&at).expect("the share goes");
    let none = reprisefs::netshare::Snapshot {
        gio: true,
        shares: Vec::new(),
    };
    ex.shares_changed(none, &mut ctx);
    assert!(!listed(&ex), "the share's folder is gone once it unmounts");
}

/// A phone's folder walked to before gvfs listed it as a share leaves no folder node behind under
/// its parent once it mounts, or once it goes.
#[test]
fn a_phones_folder_leaves_no_node_under_its_parent_after_a_mount_or_an_unmount() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let at = dir.path().join("mtp:host=Reprise_Test_Phone");
    std::fs::create_dir(&at).expect("the phone's folder");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(at.clone()), &mut ctx);
    // `tempdir` names start with a dot, so the tree hides the chain until hidden entries are shown.
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(Place::Folder(at.clone()), &mut ctx);
    let parent = Place::Folder(dir.path().to_path_buf());
    let kids = |ex: &Explorer| -> Vec<Option<Place>> {
        let Some(node) = ex.tree_path_of(&parent) else {
            return Vec::new();
        };
        let n = ex.tree.node(&node).map_or(0, |n| n.children.len());
        (0..n)
            .map(|i| {
                let mut child = node.clone();
                child.push(i);
                ex.place_of(&child)
            })
            .collect()
    };
    let phone = Some(Place::Folder(at.clone()));
    wake_until(&mut ex, &mut ctx, |ex| kids(ex).contains(&phone));

    ex.shares_changed(phone_mount(at.clone()), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| !kids(ex).contains(&phone));

    std::fs::remove_dir(&at).expect("the phone goes");
    let none = reprisefs::netshare::Snapshot {
        gio: true,
        shares: Vec::new(),
    };
    ex.shares_changed(none, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| !kids(ex).contains(&phone));
    assert_eq!(ex.place, Place::Computer);
}

#[test]
fn a_mount_landing_above_the_open_folder_moves_the_tree_under_computer() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let at = dir.path().join("mtp:host=Reprise_Test_Phone");
    let dcim = at.join("Internal shared storage/DCIM");
    std::fs::create_dir_all(&dcim).expect("the phone's folders");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dcim.clone()), &mut ctx);
    ex.shares_changed(phone_mount(at.clone()), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.tree.selected.is_some() && ex.tree.selected == ex.tree_path_of(&ex.place)
    });
    let computer = ex.tree_path_of(&Place::Computer).unwrap();
    assert_eq!(
        ex.tree.selected.as_ref().map(|p| p.len()),
        Some(computer.len() + 3),
        "DCIM is selected two levels under the phone, Computer's child"
    );
}

#[test]
fn a_mount_landing_under_the_open_folder_moves_the_tree_under_computer() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let at = dir.path().join("mtp:host=Reprise_Test_Phone");
    std::fs::create_dir(&at).expect("the phone's folder");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(at.clone()), &mut ctx);
    assert_eq!(
        ex.place.chain_in(&ex.drive_mounts)[1],
        Place::Computer,
        "before the mount, the folder hangs off a drive"
    );
    ex.shares_changed(phone_mount(at.clone()), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.tree.selected.is_some() && ex.tree.selected == ex.tree_path_of(&ex.place)
    });
    let computer = ex.tree_path_of(&Place::Computer).unwrap();
    assert_eq!(
        ex.tree.selected.as_ref().map(|p| p.len()),
        Some(computer.len() + 1),
        "the phone's folder is selected as Computer's child"
    );
}

#[test]
fn a_drive_opened_before_the_scan_lists_it_folds_the_walk_through_its_parent_drive() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let stick = dir.path().join("STICK");
    std::fs::create_dir(&stick).expect("the stick's folder");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(stick.clone()), &mut ctx);
    let old = ex.place.chain_in(&ex.drive_mounts);
    assert_eq!(
        old[1],
        Place::Computer,
        "before the scan, the folder hangs off a drive"
    );
    let parent = ex
        .tree_path_of(&old[2])
        .expect("the drive the walk went through");
    assert!(ex.tree.node(&parent).is_some_and(|n| n.expanded));

    let mut plugged = ex.drives.clone();
    plugged.push(reprisefs::places::Drive {
        mount: stick.clone(),
        device: "/dev/sdb1".into(),
        fs: "vfat".into(),
        label: Some("STICK".into()),
        removable: true,
        optical: false,
        total: 1 << 30,
        free: 1 << 29,
        used: 0,
        twin: false,
    });
    ex.drives_read("plugged".into(), plugged, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.tree.selected.is_some() && ex.tree.selected == ex.tree_path_of(&ex.place)
    });
    let computer = ex.tree_path_of(&Place::Computer).unwrap();
    assert_eq!(
        ex.tree.selected.as_ref().map(|p| p.len()),
        Some(computer.len() + 1),
        "the stick is selected as Computer's child"
    );
    assert!(
        ex.tree.node(&parent).is_some_and(|n| !n.expanded),
        "the drive walked through folds up"
    );
}

#[test]
fn an_image_opened_before_udisks_lists_its_mount_moves_the_tree_under_computer_and_redraws() {
    use reprisefs::udisks::{Image, Snapshot, Volume};
    let dir = tempfile::tempdir().expect("a temp dir");
    let stick = dir.path().join("N14BSTICK");
    std::fs::create_dir(&stick).expect("the image's folder");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(stick.clone()), &mut ctx);
    let mounted = Snapshot {
        filesystems: Vec::new(),
        disks: vec![],
        volumes: vec![Volume {
            path: "/block/loop0".into(),
            device: "/dev/loop0".into(),
            label: Some("N14BSTICK".into()),
            fs_type: "vfat".into(),
            filesystem: true,
            mounts: vec![stick.clone()],
            image: Some(Image {
                file: "/home/u/stick.iso".into(),
                loop_path: "/block/loop0".into(),
            }),
            ..Default::default()
        }],
    };
    let reply = ex.volumes_changed(mounted, &mut ctx);
    assert!(reply.redraw, "the tree moved");
    assert_eq!(
        ex.crumb_places,
        [Place::Computer, Place::Folder(stick.clone())],
        "the crumbs run through Computer to the drive"
    );
    assert!(
        ex.navrow.crumbs.crumbs[1].label.starts_with("N14BSTICK"),
        "the drive's crumb is its label"
    );
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.tree.selected.is_some() && ex.tree.selected == ex.tree_path_of(&ex.place)
    });
    let computer = ex.tree_path_of(&Place::Computer).unwrap();
    assert_eq!(
        ex.tree.selected.as_ref().map(|p| p.len()),
        Some(computer.len() + 1),
        "the image's volume is selected as Computer's child"
    );
}

#[test]
fn a_phones_folder_is_addressed_by_the_phones_name_and_reached_by_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let at = dir.path().join("mtp:host=Reprise_Test_Phone");
    let dcim = at.join("Internal shared storage/DCIM");
    std::fs::create_dir_all(&dcim).expect("the phone's folders");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dcim.clone()), &mut ctx);
    ex.portable = vec![test_phone()];
    ex.shares_changed(phone_mount(at.clone()), &mut ctx);
    assert_eq!(ex.address.text(), "Test Phone/Internal shared storage/DCIM");

    ex.run(Command::Navigate("Test Phone".into()), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.place == Place::Folder(at.clone())
    });
    assert_eq!(ex.address.text(), "Test Phone");
    ex.run(
        Command::Navigate("Test Phone/Internal shared storage/DCIM".into()),
        &mut ctx,
    );
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.place == Place::Folder(dcim.clone())
    });
}

fn space_drive(mount: &str, device: &str, removable: bool) -> reprisefs::places::Drive {
    reprisefs::places::Drive {
        mount: PathBuf::from(mount),
        device: device.into(),
        fs: "ext4".into(),
        label: None,
        removable,
        optical: false,
        total: 0,
        free: 0,
        used: 0,
        twin: false,
    }
}

/// `/` holds 100 GB with 25 free; `/run/media/u/NOREAD` cannot be read.
fn fake_statvfs(at: &Path) -> Option<(u64, u64)> {
    (at == Path::new("/")).then_some((100 << 30, 25 << 30))
}

#[test]
fn computer_shows_each_drives_total_size_and_free_space_as_read() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.statvfs = fake_statvfs;
    ex.drives = vec![
        space_drive("/", "/dev/sda2", false),
        space_drive("/run/media/u/NOREAD", "/dev/sdz1", true),
    ];
    ex.go(Place::Computer, &mut ctx);
    ex.take_space(LIST_WAIT);
    assert_eq!(ex.sv.fields, shellview::computer_fields());
    let row = |ex: &Explorer, path: &str| {
        use reprisekit::controls::listview::Rows as _;
        let i = ex.index_of(Path::new(path)).expect("listed");
        let rows = shellview::DetailsRows(&ex.sv.entries, &ex.sv.fields);
        [2, 3].map(|c| rows.cell(i, c).into_owned())
    };
    assert_eq!(row(&ex, "/"), ["100 GB", "25.0 GB"]);
    assert_eq!(
        row(&ex, "/run/media/u/NOREAD"),
        ["", ""],
        "a drive that cannot be read shows blank"
    );
    let root = ex.index_of(Path::new("/")).unwrap();
    assert_eq!(ex.sv.entries[root].detail, ["25.0 GB free of 100 GB"]);
    assert!(
        (ex.sv.entries[root].space.as_ref().unwrap().used() - 0.75).abs() < 1e-9,
        "the tile's bar fills three quarters"
    );
}

#[test]
fn a_folder_with_nothing_selected_counts_its_objects_and_the_disks_free_space() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.take_folder_free(LIST_WAIT, &mut ctx);
    assert_eq!(
        ex.status.panels[0].text, "1 object",
        "a disk that cannot be read"
    );
    ex.statvfs = |_| Some((100 << 30, 13 << 30));
    ex.run(Command::Refresh, &mut ctx);
    ex.take_folder_free(LIST_WAIT, &mut ctx);
    assert_eq!(
        ex.status.panels[0].text,
        "1 object (Disk free space: 13.0 GB)"
    );
    ex.sv.selection.set_only(Some(0));
    ex.refresh_chrome(&mut ctx);
    assert_eq!(ex.status.panels[0].text, "1 object selected");
    ex.go(Place::Computer, &mut ctx);
    let text = &ex.status.panels[0].text;
    assert!(!text.contains("free"), "Computer spans every disk: {text}");
}

static DEAD: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
static DEAD_GONE: std::sync::Condvar = std::sync::Condvar::new();

/// `/run/media/u/DEAD` answers only once [`DEAD`] is set.
fn dead_statvfs(at: &Path) -> Option<(u64, u64)> {
    if at == Path::new("/run/media/u/DEAD") {
        let held = DEAD.lock().unwrap();
        drop(DEAD_GONE.wait_while(held, |gone| !*gone).unwrap());
    }
    Some((8 << 30, 2 << 30))
}

/// A mount that does not answer holds neither the listing nor the other drives' space.
#[test]
fn a_dead_mount_stays_blank_while_the_other_drives_fill() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.statvfs = dead_statvfs;
    ex.drives = vec![
        space_drive("/", "/dev/sda2", false),
        space_drive("/run/media/u/DEAD", "/dev/sdz1", true),
    ];
    ex.go(Place::Computer, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.index_of(Path::new("/"))
            .is_some_and(|i| ex.sv.entries[i].space.is_some())
    });
    ex.take_space(std::time::Duration::from_millis(200));
    let dead = ex.index_of(Path::new("/run/media/u/DEAD")).expect("listed");
    assert_eq!(ex.sv.entries[dead].space, None);
    ex.go(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.go(Place::Computer, &mut ctx);
    assert_eq!(ex.index_of(Path::new("/run/media/u/DEAD")), Some(dead));
    assert_eq!(
        ex.spaces.out_for(Path::new("/run/media/u/DEAD")),
        1,
        "a relist joins the read still out"
    );
    let started = std::time::Instant::now();
    ex.take_space(std::time::Duration::from_secs(2));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "a read an earlier listing started is not waited for"
    );
    *DEAD.lock().unwrap() = true;
    DEAD_GONE.notify_all();
    wake_until(&mut ex, &mut ctx, |ex| ex.sv.entries[dead].space.is_some());
}

/// A fake UDisks2 whose volumes take any label but "deny", which polkit refuses, and "cancel",
/// whose prompt is dismissed.
struct Labels(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.UDisks2.Error")]
enum LabelError {
    #[zbus(error)]
    ZBus(zbus::Error),
    NotAuthorized(String),
    NotAuthorizedDismissed(String),
}

#[zbus::interface(name = "org.freedesktop.UDisks2.Filesystem")]
impl Labels {
    fn set_label(
        &self,
        label: String,
        _options: std::collections::HashMap<String, zbus::OwnedVariant>,
    ) -> Result<(), LabelError> {
        if label == "deny" {
            return Err(LabelError::NotAuthorized("Not authorized".into()));
        }
        if label == "cancel" {
            return Err(LabelError::NotAuthorizedDismissed("Dismissed".into()));
        }
        self.0.lock().unwrap().push(label);
        Ok(())
    }
}

/// The text of the box up, which it dismisses.
fn box_text(ex: &mut Explorer, ctx: &mut repriseapp::Ctx) -> String {
    let text = match ex.dialog() {
        Some(Dialog::Message { title, text, .. }) => {
            assert_eq!(title, "Rename");
            text.to_string()
        }
        _ => panic!("a box is up"),
    };
    ex.dismiss_up(ctx);
    text
}

/// F2 on a mounted FAT stick edits its label alone and sets it through UDisks2; a refusal
/// raises a box in words. Rename is greyed on the system's own drive and on a read-only one,
/// which F2 says, and on a drive UDisks2 has no tools for. The box opens on the whole label, stops at the file system's
/// longest, and a longer name or one with a character FAT refuses is refused before UDisks2 is
/// asked. A stick swapped while the box is up keeps its label.
#[test]
fn rename_sets_a_drives_label_through_udisks() {
    use reprisefs::udisks::{Snapshot, Udisks, Volume};
    let Some(bus) = reprisebus::testbus::bus() else {
        return;
    };
    const STICK: &str = "/org/freedesktop/UDisks2/block_devices/sdz1";
    const LONG: &str = "Backups of the family photo library";
    let labels = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (_service, client) = zbus::block_on(async {
        let service = zbus::connection::Builder::address(bus.1.as_str())
            .name("org.freedesktop.UDisks2")
            .serve_at(STICK, Labels(labels.clone()))
            .build()
            .await
            .expect("the service");
        let client = zbus::connection::Builder::address(bus.1.as_str())
            .build()
            .await
            .expect("the client");
        (service, client)
    });
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = Explorer::with_settings(
        Place::Folder(dir.path().to_path_buf()),
        Settings::default(),
        Vec::new().into(),
        Some(Udisks::on(client)),
        &mut ctx,
    );
    ex.drives = vec![
        space_drive("/", "/dev/sda2", false),
        space_drive("/run/media/u/DATA", "/dev/sdy1", true),
        space_drive("/run/media/u/STICK", "/dev/sdz1", true),
        space_drive("/run/media/u/BACKUP", "/dev/sdx1", true),
        space_drive("/run/media/u/IMAGE", "/dev/loop0", true),
    ];
    let volume = |path: &str, device: &str, mount: &str, fs: &str, label: &str| Volume {
        path: path.into(),
        device: device.into(),
        label: Some(label.chars().take(32).collect()),
        full_label: label.into(),
        fs_type: fs.into(),
        uuid: format!("uuid-{label}"),
        filesystem: true,
        mounts: vec![mount.into()],
        ..Default::default()
    };
    let stick = volume(STICK, "/dev/sdz1", "/run/media/u/STICK", "vfat", "STICK");
    ex.volumes = Snapshot {
        volumes: vec![
            volume("/block/sda2", "/dev/sda2", "/", "ext4", "root"),
            volume(
                "/block/sdy1",
                "/dev/sdy1",
                "/run/media/u/DATA",
                "xfs",
                "DATA",
            ),
            stick.clone(),
            volume(
                "/block/sdx1",
                "/dev/sdx1",
                "/run/media/u/BACKUP",
                "btrfs",
                LONG,
            ),
            Volume {
                read_only: true,
                ..volume(
                    "/block/loop0",
                    "/dev/loop0",
                    "/run/media/u/IMAGE",
                    "vfat",
                    "IMAGE",
                )
            },
        ],
        filesystems: vec!["vfat".into(), "ext4".into(), "btrfs".into()],
        ..Default::default()
    };
    ex.go(Place::Computer, &mut ctx);
    let row = |ex: &Explorer, at: &str| ex.index_of(Path::new(at)).expect("listed");

    ex.sv.selection.set_only(Some(row(&ex, "/")));
    assert!(!ex.menu_state().relabel, "/ is the system's own drive");
    ex.begin_rename(&mut ctx);
    assert!(ex.sv.edit.is_none(), "F2 on / opens no box");
    assert_eq!(
        box_text(&mut ex, &mut ctx),
        "Reprise doesn't rename the system's own drives."
    );

    ex.sv
        .selection
        .set_only(Some(row(&ex, "/run/media/u/DATA")));
    assert!(
        !ex.menu_state().relabel,
        "UDisks2 has no tools for xfs here"
    );
    ex.begin_rename(&mut ctx);
    assert!(
        ex.sv.edit.is_none() && ex.dialog().is_none(),
        "F2 does nothing"
    );

    ex.sv
        .selection
        .set_only(Some(row(&ex, "/run/media/u/IMAGE")));
    assert!(!ex.menu_state().relabel, "a read-only image");
    ex.begin_rename(&mut ctx);
    assert!(ex.sv.edit.is_none(), "F2 on a read-only image opens no box");
    assert_eq!(
        box_text(&mut ex, &mut ctx),
        "IMAGE is read-only, so it can't be renamed."
    );

    ex.sv
        .selection
        .set_only(Some(row(&ex, "/run/media/u/BACKUP")));
    ex.begin_rename(&mut ctx);
    let (_, edit) = ex.sv.edit.as_ref().expect("the rename box");
    assert_eq!(edit.text(), LONG, "the label whole, past the 32 shown");
    ex.sv.edit = None;

    let rename = |ex: &mut Explorer, ctx: &mut repriseapp::Ctx, to: &str| {
        let at = row(ex, "/run/media/u/STICK");
        ex.sv.selection.set_only(Some(at));
        assert!(ex.menu_state().relabel);
        // A refused name leaves its box open, and Rename does nothing while a box is open.
        ex.sv.edit = None;
        ex.begin_rename(ctx);
        let (i, edit) = ex.sv.edit.as_mut().expect("the rename box");
        assert_eq!((*i, edit.text()), (at, "STICK"));
        *edit = reprisekit::textedit::TextEdit::new(to, true);
        ex.commit_rename(ctx);
    };
    rename(&mut ex, &mut ctx, "PHOTOS");
    wake_until(&mut ex, &mut ctx, |_| !labels.lock().unwrap().is_empty());
    assert_eq!(*labels.lock().unwrap(), ["PHOTOS"]);
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);

    // The relabel rescanned this machine's own drives.
    ex.drives = vec![space_drive("/run/media/u/STICK", "/dev/sdz1", true)];
    ex.go(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.go(Place::Computer, &mut ctx);
    rename(&mut ex, &mut ctx, "deny");
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert_eq!(
        box_text(&mut ex, &mut ctx),
        "You do not have permission to rename STICK."
    );

    rename(&mut ex, &mut ctx, "-o");
    assert_eq!(
        box_text(&mut ex, &mut ctx),
        "A drive's name cannot start with a hyphen (-)."
    );

    let stick_row = row(&ex, "/run/media/u/STICK");
    rename(&mut ex, &mut ctx, "A:B");
    assert_eq!(
        box_text(&mut ex, &mut ctx),
        "A drive's name cannot contain any of the following characters:\n\
         * ? . , ; : / \\ | + = < > [ ] \"",
        "refused before UDisks2 is asked"
    );
    let (i, edit) = ex.sv.edit.as_mut().expect("the rename box is open again");
    assert_eq!(
        (*i, edit.text()),
        (stick_row, "A:B"),
        "the box holds the typed name to fix"
    );
    edit.key(reprisekit::textedit::EditKey::Insert("AB".into()));
    assert_eq!(edit.text(), "AB", "the typed name opens selected");
    ex.commit_rename(&mut ctx);
    wake_until(&mut ex, &mut ctx, |_| labels.lock().unwrap().len() == 2);
    assert_eq!(labels.lock().unwrap()[1], "AB", "the fixed name renames");
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    ex.drives = vec![space_drive("/run/media/u/STICK", "/dev/sdz1", true)];
    ex.go(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.go(Place::Computer, &mut ctx);

    rename(&mut ex, &mut ctx, "HOLIDAY 2026");
    assert_eq!(
        box_text(&mut ex, &mut ctx),
        "The name is too long for this drive (at most 11 characters)."
    );
    ex.begin_rename(&mut ctx);
    let (_, edit) = ex.sv.edit.as_mut().expect("the rename box");
    edit.key(reprisekit::textedit::EditKey::Insert("HOLIDAY 2026".into()));
    assert_eq!(edit.text(), "HOLIDAY 202", "a FAT label holds 11 bytes");
    ex.sv.edit = None;

    ex.begin_rename(&mut ctx);
    let swapped = Volume {
        uuid: "uuid-another-stick".into(),
        ..stick.clone()
    };
    ex.volumes.volumes = vec![swapped];
    let (_, edit) = ex.sv.edit.as_mut().expect("the rename box");
    *edit = reprisekit::textedit::TextEdit::new("MUSIC", true);
    ex.commit_rename(&mut ctx);
    assert_eq!(
        box_text(&mut ex, &mut ctx),
        "The drive changed; nothing was renamed."
    );
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    assert_eq!(
        *labels.lock().unwrap(),
        ["PHOTOS", "AB"],
        "only the named calls labelled"
    );

    // A drive's sheet checks the label as Rename does and sets it the same way.
    ex.volumes.volumes = vec![stick.clone()];
    let sheet = crate::dialogs::SheetId {
        win: crate::props_dialog::PROPS,
        opened: 0,
    };
    ex.relabel_from_sheet(stick.clone(), "HOLIDAY 2026".into(), sheet, true, &mut ctx);
    assert_eq!(
        box_text(&mut ex, &mut ctx),
        "The name is too long for this drive (at most 11 characters)."
    );
    ex.relabel_from_sheet(stick.clone(), "TRIP".into(), sheet, false, &mut ctx);
    wake_until(&mut ex, &mut ctx, |_| labels.lock().unwrap().len() == 3);
    assert_eq!(labels.lock().unwrap()[2], "TRIP");
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);

    // After Apply the drive wears the new label; the sheet still holds the volume it opened on.
    let relabelled = Volume {
        label: Some("TRIP".into()),
        full_label: "TRIP".into(),
        ..stick.clone()
    };
    ex.volumes.volumes = vec![relabelled];
    ex.relabel_from_sheet(stick.clone(), "BEACH".into(), sheet, true, &mut ctx);
    wake_until(&mut ex, &mut ctx, |_| labels.lock().unwrap().len() == 4);
    assert_eq!(
        labels.lock().unwrap()[3],
        "BEACH",
        "a second label from one sheet"
    );
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);

    ex.volumes.volumes = vec![Volume {
        uuid: "uuid-another-stick".into(),
        ..stick.clone()
    }];
    ex.relabel_from_sheet(stick.clone(), "MUSIC".into(), sheet, true, &mut ctx);
    assert_eq!(
        box_text(&mut ex, &mut ctx),
        "The drive changed; nothing was renamed."
    );

    // An open sheet holds a label as its own only once UDisks2 set it.
    use crate::props_dialog::tests::{drive_sheet, type_name};
    use reprisekit::controls::propsheet::Event as SheetEvent;
    ex.volumes.volumes = vec![stick.clone()];
    ex.props = Some(drive_sheet(stick.clone(), "STICK"));
    let apply = |ex: &mut Explorer, ctx: &mut repriseapp::Ctx, to: &str| {
        if let Some(p) = ex.props.as_mut() {
            type_name(p, to);
            p.sheet.set_apply_enabled(true);
        }
        ex.props_outcome(SheetEvent::Apply, ctx);
    };
    let lit = |ex: &Explorer| ex.props.as_ref().expect("the sheet").sheet.apply_lit();
    let title = |ex: &Explorer| ex.props.as_ref().expect("the sheet").title();
    assert_eq!(title(&ex), "STICK Properties");

    apply(&mut ex, &mut ctx, "cancel");
    assert!(!lit(&ex), "Apply greys while the label is written");
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    assert!(ex.dialog().is_none(), "a dismissed prompt says nothing");
    let p = ex.props.as_ref().expect("the sheet stays up");
    assert_eq!(p.name(), "cancel", "the typed label stays");
    assert!(lit(&ex), "Apply lit to try again");

    apply(&mut ex, &mut ctx, "deny");
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    assert_eq!(
        box_text(&mut ex, &mut ctx),
        "You do not have permission to rename STICK."
    );
    let p = ex.props.as_ref().expect("the sheet stays up");
    assert_eq!(p.label_move().as_deref(), Some("deny"));
    assert!(lit(&ex));
    assert_eq!(
        title(&ex),
        "STICK Properties",
        "a refused label leaves the title"
    );

    let written = labels.lock().unwrap().len();
    apply(&mut ex, &mut ctx, "SUN");
    ex.props_outcome(SheetEvent::Apply, &mut ctx);
    ex.props_outcome(SheetEvent::Ok, &mut ctx);
    assert_eq!(ex.jobs_pending, 1, "one label write at a time");
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    assert_eq!(labels.lock().unwrap()[written..], ["SUN"]);
    let p = ex.props.as_ref().expect("Apply keeps the sheet");
    assert_eq!((p.opened_name.as_str(), p.label_move()), ("SUN", None));
    assert!(!lit(&ex));
    assert_eq!(
        title(&ex),
        "SUN Properties",
        "the title follows the set label"
    );

    // Each set label rescans this machine's drives; the sheet names its drive among these.
    ex.drives = vec![
        space_drive("/run/media/u/DATA", "/dev/sdy1", true),
        space_drive("/run/media/u/STICK", "/dev/sdz1", true),
    ];
    apply(&mut ex, &mut ctx, "");
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    assert_eq!(labels.lock().unwrap().last().map(String::as_str), Some(""));
    assert_eq!(
        title(&ex),
        "Removable Disk (STICK) Properties",
        "DATA has no label either, so the cleared drive adds its folder"
    );
    ex.drives = vec![
        space_drive("/run/media/u/DATA", "/dev/sdy1", true),
        space_drive("/run/media/u/STICK", "/dev/sdz1", true),
    ];
    apply(&mut ex, &mut ctx, "SUN");
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    assert_eq!(
        title(&ex),
        "SUN Properties",
        "a name of its own drops the folder"
    );

    if let Some(p) = ex.props.as_mut() {
        type_name(p, "MOON");
    }
    ex.props_outcome(SheetEvent::Ok, &mut ctx);
    assert!(ex.props.is_some(), "OK waits for the label");
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    assert_eq!(
        labels.lock().unwrap().last().map(String::as_str),
        Some("MOON")
    );
    assert!(ex.props.is_none(), "OK closes once the label is set");

    // An unmounted volume's sheet is titled as its row in Computer once its label is set.
    let unmounted = Volume {
        mounts: Vec::new(),
        ..stick
    };
    ex.volumes.volumes = vec![unmounted.clone()];
    let mut sheet = drive_sheet(unmounted, "STICK");
    sheet.drive = None;
    ex.props = Some(sheet);
    apply(&mut ex, &mut ctx, "SUN");
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    assert_eq!(title(&ex), "SUN (/dev/sdz1) Properties");
}

#[test]
fn a_drive_sheet_closes_once_its_volume_leaves_its_mount() {
    use crate::props_dialog::tests::drive_sheet;
    use reprisefs::udisks::{Snapshot, Volume};
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let stick = Volume {
        path: "/block/sdz1".into(),
        device: "/dev/sdz1".into(),
        label: Some("STICK".into()),
        fs_type: "vfat".into(),
        uuid: "uuid-stick".into(),
        size: 8 << 30,
        filesystem: true,
        mounts: vec!["/run/media/u/STICK".into()],
        ..Default::default()
    };
    let snap = |v: Volume| Snapshot {
        volumes: vec![v],
        ..Default::default()
    };
    ex.volumes = snap(stick.clone());
    ex.props = Some(drive_sheet(stick.clone(), "STICK"));
    assert_eq!(ex.sheet_volume(), Some(&stick));

    let relabelled = Volume {
        label: Some("SUN".into()),
        ..stick.clone()
    };
    ex.volumes_changed(snap(relabelled), &mut ctx);
    assert!(ex.props.is_some(), "a new label keeps the sheet");

    let other = Volume {
        uuid: "uuid-other".into(),
        ..stick.clone()
    };
    ex.volumes_changed(snap(other), &mut ctx);
    assert!(ex.props.is_none(), "another stick where it was closes it");

    ex.volumes = snap(stick.clone());
    ex.props = Some(drive_sheet(stick.clone(), "STICK"));
    let unmounted = Volume {
        mounts: Vec::new(),
        ..stick
    };
    ex.volumes_changed(snap(unmounted), &mut ctx);
    assert!(ex.props.is_none(), "an unmount closes it");
}

/// A fake UDisks2 holding one removable drive with one unmounted file system, `block`, whose
/// drive and uuid `StickState` says; PowerOff on a drive is logged.
struct Stick(std::sync::Arc<std::sync::Mutex<StickState>>);

struct StickState {
    drive: &'static str,
    uuid: &'static str,
    powered_off: Vec<&'static str>,
}

struct StickDrive(std::sync::Arc<std::sync::Mutex<StickState>>, &'static str);

const STICK_BLOCK: &str = "/org/freedesktop/UDisks2/block_devices/sdz1";
const STICK_DRIVES: &str = "/org/freedesktop/UDisks2/drives";

#[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
impl Stick {
    fn get_managed_objects(&self) -> reprisefs::udisks::Objects {
        use reprisefs::udisks::{BLOCK_IFACE, DRIVE_IFACE, FILESYSTEM_IFACE, Props};
        use zbus::{ObjectPath, OwnedObjectPath, Variant as Value};
        let st = self.0.lock().unwrap();
        let var = |v: Value<'_>| zbus::OwnedVariant::try_from(v).unwrap();
        let text = |t: &str| var(Value::from(t));
        let flag = |f: bool| var(Value::from(f));
        let object = |p: &str| var(Value::from(ObjectPath::try_from(p.to_string()).unwrap()));
        let bytes = |t: &str| {
            let mut b = t.as_bytes().to_vec();
            b.push(0);
            var(Value::from(b))
        };
        let props = |pairs: Vec<(&str, zbus::OwnedVariant)>| -> Props {
            pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
        };
        let mut all = reprisefs::udisks::Objects::new();
        for drive in ["Stick", "Other"] {
            all.insert(
                OwnedObjectPath::try_from(format!("{STICK_DRIVES}/{drive}")).unwrap(),
                [(
                    DRIVE_IFACE.to_string(),
                    props(vec![
                        ("Vendor", text("Vendor")),
                        ("Model", text(drive)),
                        ("Removable", flag(true)),
                        ("MediaRemovable", flag(true)),
                        ("Ejectable", flag(false)),
                        ("CanPowerOff", flag(true)),
                        ("Optical", flag(false)),
                        ("ConnectionBus", text("usb")),
                    ]),
                )]
                .into(),
            );
        }
        let block = props(vec![
            ("Device", bytes("/dev/sdz1")),
            ("Drive", object(&format!("{STICK_DRIVES}/{}", st.drive))),
            ("IdLabel", text("STICK")),
            ("IdType", text("vfat")),
            ("IdUUID", text(st.uuid)),
            ("HintIgnore", flag(false)),
            ("HintSystem", flag(false)),
            ("HintAuto", flag(true)),
            ("CryptoBackingDevice", object("/")),
            ("Size", var(Value::from(8u64 << 30))),
        ]);
        all.insert(
            OwnedObjectPath::try_from(STICK_BLOCK.to_string()).unwrap(),
            [
                (BLOCK_IFACE.to_string(), block),
                (
                    FILESYSTEM_IFACE.to_string(),
                    props(vec![(
                        "MountPoints",
                        var(Value::from(Vec::<Vec<u8>>::new())),
                    )]),
                ),
            ]
            .into(),
        );
        all
    }
}

#[zbus::interface(name = "org.freedesktop.UDisks2.Drive")]
impl StickDrive {
    fn power_off(&self, _options: std::collections::HashMap<String, zbus::OwnedVariant>) {
        self.0.lock().unwrap().powered_off.push(self.1);
    }
}

fn stick_volume(drive: &str, uuid: &str) -> reprisefs::udisks::Volume {
    reprisefs::udisks::Volume {
        path: STICK_BLOCK.into(),
        device: "/dev/sdz1".into(),
        disk: Some(format!("{STICK_DRIVES}/{drive}")),
        label: Some("STICK".into()),
        full_label: "STICK".into(),
        fs_type: "vfat".into(),
        uuid: uuid.into(),
        size: 8 << 30,
        filesystem: true,
        ..Default::default()
    }
}

fn stick_snapshot(drive: &str, uuid: &str) -> reprisefs::udisks::Snapshot {
    reprisefs::udisks::Snapshot {
        disks: vec![reprisefs::udisks::Disk {
            path: format!("{STICK_DRIVES}/{drive}"),
            removable: true,
            can_power_off: true,
            ..Default::default()
        }],
        volumes: vec![stick_volume(drive, uuid)],
        ..Default::default()
    }
}

/// A fake UDisks2's state and a client of it; dropping it ends its bus.
struct StickService {
    state: std::sync::Arc<std::sync::Mutex<StickState>>,
    client: zbus::Connection,
    _service: zbus::Connection,
    _bus: reprisebus::testbus::Bus,
}

/// The fake holding "Stick"; None without a test bus.
fn stick_service() -> Option<StickService> {
    let bus = reprisebus::testbus::bus()?;
    let state = std::sync::Arc::new(std::sync::Mutex::new(StickState {
        drive: "Stick",
        uuid: "uuid-stick",
        powered_off: Vec::new(),
    }));
    let (service, client) = zbus::block_on(async {
        let mut service = zbus::connection::Builder::address(bus.1.as_str())
            .name("org.freedesktop.UDisks2")
            .serve_at("/org/freedesktop/UDisks2", Stick(state.clone()));
        for drive in ["Stick", "Other"] {
            service = service.serve_at(
                format!("{STICK_DRIVES}/{drive}"),
                StickDrive(state.clone(), drive),
            );
        }
        let service = service.build().await.expect("the service");
        let client = zbus::connection::Builder::address(bus.1.as_str())
            .build()
            .await
            .expect("the client");
        (service, client)
    });
    Some(StickService {
        state,
        client,
        _service: service,
        _bus: bus,
    })
}

/// Eject in the Folders pane takes off the drive the node was noted with, and nothing once
/// another one sits at its path.
#[test]
fn eject_on_a_drives_node_acts_on_the_drive_its_menu_opened_on() {
    use reprisefs::itemmenu::Verb;
    let Some(stick) = stick_service() else {
        return;
    };
    let (state, client) = (&stick.state, stick.client.clone());
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = Explorer::with_settings(
        Place::Folder(dir.path().to_path_buf()),
        Settings::default(),
        Vec::new().into(),
        Some(reprisefs::udisks::Udisks::on(client)),
        &mut ctx,
    );
    let node = (Place::Folder("/dev/sdz1".into()), vec![0]);
    for (now, came_off) in [("Other", false), ("Stick", true)] {
        ex.volumes = stick_snapshot("Stick", "uuid-stick");
        ex.node_subject = Some(node.clone());
        ex.node_volume = ex.volume_at("/dev/sdz1".as_ref()).cloned();
        assert!(ex.node_volume.is_some());
        let uuid = if now == "Stick" {
            "uuid-stick"
        } else {
            "uuid-other"
        };
        state.lock().unwrap().drive = now;
        state.lock().unwrap().uuid = uuid;
        ex.volumes = stick_snapshot(now, uuid);
        ex.run(Command::Node(Verb::Eject), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
        let off = state.lock().unwrap().powered_off.clone();
        assert_eq!(off, if came_off { vec!["Stick"] } else { vec![] }, "{now}");
    }
}

/// Eject on the sheet of an unmounted volume powers off the drive of the volume the sheet opened
/// on, and nothing once another stick sits at the same device path.
#[test]
fn eject_on_an_unmounted_volumes_sheet_acts_on_the_volume_it_opened_on() {
    use crate::props_dialog::tests::drive_sheet;
    use reprisefs::udisks::Udisks;
    use reprisekit::controls::{filesheet, form, propsheet};
    let Some(stick) = stick_service() else {
        return;
    };
    let (state, client) = (&stick.state, stick.client.clone());
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = Explorer::with_settings(
        Place::Folder(dir.path().to_path_buf()),
        Settings::default(),
        Vec::new().into(),
        Some(Udisks::on(client)),
        &mut ctx,
    );
    let eject = |ex: &mut Explorer, ctx: &mut repriseapp::Ctx| {
        ex.props_outcome(
            propsheet::Event::Page(0, form::Event::Pressed(filesheet::EJECT)),
            ctx,
        );
        wake_until(ex, ctx, |ex| ex.jobs_pending == 0);
    };
    let open_sheet = |ex: &mut Explorer| {
        let mut sheet = drive_sheet(stick_volume("Stick", "uuid-stick"), "STICK");
        sheet.drive = None;
        ex.props = Some(sheet);
    };

    ex.volumes = stick_snapshot("Stick", "uuid-stick");
    open_sheet(&mut ex);
    eject(&mut ex, &mut ctx);
    assert_eq!(
        state.lock().unwrap().powered_off,
        ["Stick"],
        "the drive of the volume the sheet opened on is powered off"
    );
    assert!(ex.props.is_none(), "the sheet closes with Eject");

    state.lock().unwrap().powered_off.clear();
    state.lock().unwrap().drive = "Other";
    state.lock().unwrap().uuid = "uuid-other";
    ex.volumes = stick_snapshot("Other", "uuid-other");
    open_sheet(&mut ex);
    eject(&mut ex, &mut ctx);
    assert_eq!(
        state.lock().unwrap().powered_off,
        Vec::<&str>::new(),
        "another stick at the sheet's device path is left alone"
    );
}

#[test]
fn a_relabel_refusal_reads_in_words() {
    use reprisefs::udisks::{Error, ErrorKind};
    let failed = |message: &str| Error {
        kind: ErrorKind::Other,
        message: message.into(),
        came_off: Vec::new(),
        stuck: None,
    };
    let text = |fs: &str, message: &str| {
        crate::volumes::relabel_failed_text("STICK", fs, &failed(message))
    };
    assert_eq!(
        text(
            "vfat",
            "Label for VFAT filesystem must be at most 11 characters long."
        ),
        "The name is too long for this drive (at most 11 characters)."
    );
    assert_eq!(
        text("ext4", "Error setting label: label too long"),
        "The name is too long for this drive (at most 16 characters).",
        "a type's own limit where UDisks2 names none"
    );
    assert_eq!(
        text("udf", "label too long"),
        "The name is too long for this drive."
    );
    assert_eq!(text("vfat", ""), "Cannot rename STICK.");
    assert_eq!(text("vfat", "Invalid label"), "Cannot rename STICK.");
}

#[test]
fn the_main_window_icon_is_the_shown_places() {
    use repriseapp::Extended;
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let ex = test_explorer(Place::Computer, &mut ctx);
    let mut app = Lazy {
        start: Start {
            place: Place::Computer,
            dir: None,
            select: Vec::new(),
            alone: None,
            connect: None,
            search: None,
            tabs: None,
        },
        inner: None,
        units: TextUnits::ONE,
    };
    assert_eq!(
        app.window_icon(MAIN),
        Some("computer"),
        "before the window loads"
    );
    app.inner = Some(ex);
    assert_eq!(app.window_icon(MAIN), Some("computer"));
    let ex = app.inner.as_mut().expect("the window");
    ex.go(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    assert_eq!(app.window_icon(MAIN), Some("folder"));
    let ex = app.inner.as_mut().expect("the window");
    ex.go(Place::Computer, &mut ctx);
    assert_eq!(app.window_icon(MAIN), Some("computer"), "back at Computer");

    let public = dir.path().join("Public");
    std::fs::create_dir(&public).expect("mkdir");
    let art = tempfile::tempdir().expect("a temp dir");
    let mut shown_with = |drawn: &[&str]| {
        let drawn: Vec<_> = drawn.iter().map(|n| (*n, 0x20_40_80)).collect();
        let root = art.path().join(drawn.len().to_string());
        ctx.icons = crate::live::tests::svg_theme(&root, &drawn, &[]);
        let ex = app.inner.as_mut().expect("the window");
        ex.specials = vec![(public.clone(), "folder-publicshare")];
        ex.go(Place::Computer, &mut ctx);
        ex.go(Place::Folder(public.clone()), &mut ctx);
        app.window_icon(MAIN)
    };
    assert_eq!(
        shown_with(&["folder", "folder-publicshare"]),
        Some("folder-publicshare")
    );
    assert_eq!(
        shown_with(&["folder"]),
        Some("folder"),
        "a theme without the folder's own icon"
    );
}

#[test]
fn a_special_folder_and_a_drive_wear_their_own_icons_before_the_plain_folder() {
    let specials = [(PathBuf::from("/home/u/Pictures"), "folder-pictures")];
    let drives = [space_drive("/run/media/u/STICK", "/dev/sdz1", true)];
    let icons =
        |path: &str| crate::chrome::place_icons(&Place::Folder(path.into()), &drives, &specials);
    assert_eq!(icons("/home/u/Pictures"), ["folder-pictures", "folder"]);
    assert_eq!(
        icons("/run/media/u/STICK"),
        ["drive-removable-media", "folder"]
    );
    assert_eq!(icons("/home/u/Pictures/2026"), ["folder"]);
}

/// The volume and phone monitors' first answers often come in the same wake as the first icons.
#[test]
fn icons_landing_with_an_unchanged_volume_or_device_list_redraw_the_window() {
    for portable in [false, true] {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
        let icon = dir.path().join("waited.png").to_string_lossy().into_owned();
        assert!(ex.chrome_waits.get(&mut ctx.icons, &icon, 16).is_err());
        let landed = Some(reprisekit::raster::Canvas::new(16, 16));
        ctx.icons.put_files(vec![(icon, 16, landed)]);
        if portable {
            let (tx, rx) = std::sync::mpsc::channel();
            ex.portable_changes = Some(rx);
            tx.send(ex.portable.clone()).unwrap();
        } else {
            let (tx, rx) = std::sync::mpsc::channel();
            ex.volume_changes = Some(rx);
            tx.send(ex.volumes.clone()).unwrap();
        }
        assert!(
            ex.wake(&mut ctx).redraw,
            "portable {portable}: the landed icon is drawn"
        );
    }
}

#[test]
fn play_with_no_installed_player_says_so_and_opens_no_chooser() {
    for (mime, says) in [
        ("audio/ogg", "No installed program plays these songs."),
        ("video/mp4", "No installed program plays these videos."),
    ] {
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder("/tmp".into()), &mut ctx);
        ex.app_index = opener_index();
        let mut media = item("a", false, 10, "Media", None);
        media.mime = Some(mime.into());
        ex.items = vec![media];
        ex.sv.selection.set_only(Some(0));
        let reply = ex.run(Command::PlaySelection, &mut ctx);
        assert!(reply.spawn.is_empty());
        assert!(
            matches!(ex.dialog(), Some(Dialog::Message { title, text, .. })
                if title == "Play" && text.starts_with(says)),
            "{mime}"
        );
    }
}

#[test]
fn network_says_what_is_missing_over_the_servers_found_all_the_same() {
    use reprisefs::netshare::browse::Missing;
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    ex.items = vec![item("nas", false, 0, "Server", None)];
    for (missing, says) in [
        (Missing::Gvfs, "Finding servers needs gvfs,"),
        (Missing::Smb, "Finding SMB servers needs gvfs's SMB"),
    ] {
        ex.unread = Some(crate::place::Unread::Missing(missing));
        ex.sv.selection.clear();
        ex.refresh_chrome(&mut ctx);
        let text = &ex.status.panels[0].text;
        assert!(text.starts_with(says), "{text}");
        ex.sv.selection.set_only(Some(0));
        ex.refresh_chrome(&mut ctx);
        let text = &ex.status.panels[0].text;
        assert!(!text.starts_with(says), "one server picked: {text}");
    }
}

/// A locked container and its cleartext volume. The call named `held` waits, as on a password
/// prompt, until `held` is cleared, and fails as dismissed when `dismissed`.
#[derive(Default)]
struct VaultState {
    calls: Vec<&'static str>,
    held: Option<&'static str>,
    dismissed: bool,
}

type Vault = std::sync::Arc<std::sync::Mutex<VaultState>>;

const VAULT: &str = "/org/freedesktop/UDisks2/block_devices/sdz1";
const VAULT_CLEAR: &str = "/org/freedesktop/UDisks2/block_devices/dm_2d0";

fn vault_call(vault: &Vault, call: &'static str) -> Result<(), LabelError> {
    vault.lock().unwrap().calls.push(call);
    while vault.lock().unwrap().held == Some(call) {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    match std::mem::take(&mut vault.lock().unwrap().dismissed) {
        true => Err(LabelError::NotAuthorizedDismissed("Dismissed".into())),
        false => Ok(()),
    }
}

type VaultOptions = std::collections::HashMap<String, zbus::OwnedVariant>;

struct VaultEncrypted(Vault);

#[zbus::interface(name = "org.freedesktop.UDisks2.Encrypted")]
impl VaultEncrypted {
    fn unlock(
        &self,
        _passphrase: String,
        _options: VaultOptions,
    ) -> Result<zbus::OwnedObjectPath, LabelError> {
        vault_call(&self.0, "Unlock")?;
        Ok(zbus::OwnedObjectPath::try_from(VAULT_CLEAR).unwrap())
    }

    fn lock(&self, _options: VaultOptions) -> Result<(), LabelError> {
        vault_call(&self.0, "Lock")
    }
}

struct VaultFilesystem(Vault, String);

#[zbus::interface(name = "org.freedesktop.UDisks2.Filesystem")]
impl VaultFilesystem {
    fn mount(&self, _options: VaultOptions) -> Result<String, LabelError> {
        vault_call(&self.0, "Mount")?;
        Ok(self.1.clone())
    }

    fn unmount(&self, _options: VaultOptions) -> Result<(), LabelError> {
        vault_call(&self.0, "Unmount")
    }
}

/// Cancel in Unlock Drive while its unlock waits on the administrator's password leaves the drive
/// locked and the window where it is, whenever the password is typed after all.
#[test]
fn a_cancel_while_the_unlock_runs_leaves_the_drive_locked_and_unopened() {
    use reprisefs::udisks::{Udisks, Volume};
    let Some(bus) = reprisebus::testbus::bus() else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let inside = tempfile::tempdir().expect("a temp dir");
    let at = inside.path().to_str().unwrap().to_string();
    let vault = Vault::default();
    let (_service, client) = zbus::block_on(async {
        let service = zbus::connection::Builder::address(bus.1.as_str())
            .name("org.freedesktop.UDisks2")
            .serve_at(VAULT, VaultEncrypted(vault.clone()))
            .serve_at(VAULT_CLEAR, VaultFilesystem(vault.clone(), at))
            .build()
            .await
            .expect("the service");
        let client = zbus::connection::Builder::address(bus.1.as_str())
            .build()
            .await
            .expect("the client");
        (service, client)
    });
    let mut ctx = test_ctx();
    let start = Place::Folder(dir.path().to_path_buf());
    let mut ex = Explorer::with_settings(
        start.clone(),
        Settings::default(),
        Vec::new().into(),
        Some(Udisks::on(client)),
        &mut ctx,
    );
    let locked = Volume {
        path: VAULT.into(),
        encrypted: true,
        ..Default::default()
    };
    // The call the box is cancelled in, whether its prompt is dismissed, and the calls made.
    for (held, dismissed, calls) in [
        ("Unlock", true, vec!["Unlock"]),
        ("Unlock", false, vec!["Unlock", "Lock"]),
        ("Mount", false, vec!["Unlock", "Mount", "Unmount", "Lock"]),
    ] {
        *vault.lock().unwrap() = VaultState {
            held: Some(held),
            ..VaultState::default()
        };
        ex.mount_and_open(locked.clone(), &mut ctx);
        submit_passphrase(&mut ex, &mut ctx);
        wake_until(&mut ex, &mut ctx, |_| {
            vault.lock().unwrap().calls.last() == Some(&held)
        });
        ex.dialog_event(Event::CloseRequest, &mut ctx);
        assert!(ex.dialog().is_none());
        vault.lock().unwrap().dismissed = dismissed;
        vault.lock().unwrap().held = None;
        wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
        assert_eq!(vault.lock().unwrap().calls, calls, "{held} {dismissed}");
        assert!(ex.dialog().is_none(), "nothing to tell");
        assert_eq!(ex.place, start);
    }

    *vault.lock().unwrap() = VaultState::default();
    ex.mount_and_open(locked, &mut ctx);
    submit_passphrase(&mut ex, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    assert_eq!(vault.lock().unwrap().calls, ["Unlock", "Mount"]);
    assert_eq!(ex.place, Place::Folder(inside.path().to_path_buf()));
}

fn submit_passphrase(ex: &mut Explorer, ctx: &mut Ctx) {
    for ch in "secret".chars() {
        let typed = ch.to_string();
        let key = repriseapp::KeyInput {
            edit: reprisekit::textedit::key_for(ch as u32, false, false, Some(&typed)),
            utf8: Some(typed),
            ..key_in(ch as u32)
        };
        ex.dialog_event(Event::Key(key), ctx);
    }
    ex.dialog_event(
        Event::Key(key_in(reprisekit::textedit::keysym::RETURN)),
        ctx,
    );
}
