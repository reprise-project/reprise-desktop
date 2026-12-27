use super::*;
use reprisebus::testsession::TestDir as _;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

fn args(a: &[&str]) -> Vec<OsString> {
    a.iter().map(OsString::from).collect()
}

#[test]
fn a_task_runs_only_under_its_own_switch() {
    for bad in [
        &[][..],
        &["mia", "keep"],
        &["mia", "on"],
        &["--delete", "mia", "on"],
        &["--add", "mia", "on"],
        &["--remote-log-on", "mia", "standard", "keep", "Mia"],
        &["--remote-log-on", "mia", "keep"],
        &["--expire", "mia", "on"],
        &["--delete=mia", "keep"],
        &["--Delete", "mia", "keep"],
        &["-", "--delete", "mia", "keep"],
    ] {
        assert!(Task::parse(&args(bad)).is_err(), "{bad:?} is refused");
    }
}

#[test]
fn only_the_shared_folders_people_leave_files_in_are_walked() {
    assert_eq!(
        SHARED,
        [
            ("/tmp", Rule::Hand),
            ("/var/tmp", Rule::Hand),
            ("/dev/shm", Rule::Hand),
            ("/var/spool/mail", Rule::Mail),
            ("/var/mail", Rule::Mail),
            ("/var/spool/cron", Rule::Remove),
            ("/var/spool/atd", Rule::Remove),
            ("/var/spool/at", Rule::Remove),
        ]
    );
}

#[test]
fn root_s_ids_are_given_out_and_an_unused_one_is_free() {
    assert_eq!(free(Db::Passwd, 0).ok(), Some(false));
    assert_eq!(free(Db::Group, 0).ok(), Some(false));
    assert_eq!(free(Db::Passwd, 4_000_000_123).ok(), Some(true));
    assert_eq!(free(Db::Group, 4_000_000_123).ok(), Some(true));
}

/// A walk handing `uid`'s files to the test's own ids, which the test may set on its own files.
#[expect(clippy::disallowed_methods, reason = "a root helper links libc alone")]
fn walk(uid: u32, gid: Option<u32>) -> Walk {
    // SAFETY: getuid and getgid cannot fail.
    let me = unsafe { (libc::getuid(), libc::getgid()) };
    Walk::new(uid, gid, me, Box::new(|| Ok(())))
}

/// Holds `a/one`, `a/sub/two` and a link `a/out` to `b`, which holds `three`.
fn scratch() -> (tempfile::TempDir, u32, u32) {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("a/sub")).unwrap();
    std::fs::create_dir(d.path().join("b")).unwrap();
    std::fs::write(d.path().join("a/one"), "").unwrap();
    std::fs::write(d.path().join("a/sub/two"), "").unwrap();
    std::fs::write(d.path().join("b/three"), "").unwrap();
    std::os::unix::fs::symlink(d.path().join("b"), d.path().join("a/out")).unwrap();
    let m = std::fs::metadata(d.path().join("a/one")).unwrap();
    (d, m.uid(), m.gid())
}

#[test]
fn every_entry_of_the_uid_is_handed_over_and_a_link_is_removed_not_followed() {
    let (d, uid, _) = scratch();
    let mut w = walk(uid, None);
    w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT).unwrap();
    assert_eq!(w.left, Vec::<String>::new());
    assert_eq!(
        (w.handed, w.removed),
        (3, 1),
        "one, sub and sub/two handed, the link removed, b/three untouched"
    );
    assert!(!d.path().join("a/out").exists());
    assert!(d.path().join("b/three").exists());
    let mut w = walk(uid + 1, None);
    w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT).unwrap();
    assert_eq!(w.handed, 0, "another uid's files are left");
}

#[test]
fn the_group_is_handed_over_only_when_given() {
    let (d, uid, gid) = scratch();
    let mut w = walk(uid + 1, Some(gid));
    w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT).unwrap();
    assert_eq!(w.handed, 4);
    let mut w = walk(uid + 1, Some(gid + 1));
    w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT).unwrap();
    assert_eq!(w.handed, 0);
}

#[test]
fn a_shared_folder_that_is_a_link_or_missing_is_skipped() {
    let (d, uid, _) = scratch();
    let link = d.path().join("link");
    std::os::unix::fs::symlink(d.path().join("b"), &link).unwrap();
    let mut w = walk(uid, None);
    w.folder(&link, Rule::Hand, FOLDER_LIMIT).unwrap();
    w.folder(&d.path().join("gone"), Rule::Hand, FOLDER_LIMIT).unwrap();
    w.folder(&d.path().join("b/three"), Rule::Hand, FOLDER_LIMIT).unwrap();
    assert_eq!((w.handed, w.left.len()), (0, 0));
}

#[test]
fn a_walk_out_of_time_is_told() {
    let (d, uid, _) = scratch();
    let mut w = walk(uid, None);
    let a = d.path().join("a");
    w.folder(&a, Rule::Hand, Duration::ZERO).unwrap();
    assert_eq!(w.left, [format!("{a:?}: stopped after 0 s")]);
    assert_eq!(w.handed, 0);
}

#[test]
fn the_walk_stops_once_the_uid_is_given_out() {
    let (d, uid, _) = scratch();
    let me = (uid, 0);
    let mut w = Walk::new(uid, None, me, Box::new(|| Err(Taken("uid 1001 is in use".into()))));
    assert_eq!(
        w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT),
        Err(Taken("uid 1001 is in use".into()))
    );
    assert_eq!(w.handed, 0);
}

#[test]
fn a_folder_that_cannot_be_read_is_told_with_its_name_escaped() {
    let (d, uid, _) = scratch();
    let shut = d.path().join("a/sub/\u{202e}gpj.\nsh");
    std::fs::create_dir(&shut).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    let mut w = walk(uid, None);
    w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    let parent = d.path().join("a/sub").display().to_string();
    assert_eq!(
        w.left,
        [format!("\"{parent}/\\u{{202e}}gpj.\\nsh\": Permission denied")],
        "the name escaped, no os error number"
    );
}

#[test]
fn a_home_under_a_folder_others_can_write_is_not_locked() {
    let d = tempfile::tempdir_in("/tmp").unwrap();
    let home = d.path().join("sam");
    std::fs::create_dir(&home).unwrap();
    let uid = std::fs::metadata(&home).unwrap().uid();
    let told = lock_home(&home, uid, (uid, 0)).unwrap_err();
    assert!(told.ends_with("a folder above it is not root's alone"), "{told}");
}

fn mode(p: &Path) -> u32 {
    std::fs::symlink_metadata(p).unwrap().mode() & 0o7777
}

#[test]
fn a_handed_file_loses_write_for_others_and_a_fifo_and_socket_are_removed() {
    let (d, uid, _) = scratch();
    let a = d.path().join("a");
    let set = |p: &str, m| {
        std::fs::set_permissions(a.join(p), std::fs::Permissions::from_mode(m)).unwrap()
    };
    std::fs::write(a.join("open"), "").unwrap();
    set("open", 0o666);
    std::fs::write(a.join("setid"), "").unwrap();
    set("setid", 0o6775);
    set("sub", 0o1777);
    let fifo = std::ffi::CString::new(a.join("fifo").as_os_str().as_bytes()).unwrap();
    // SAFETY: `fifo` is NUL-terminated.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o666) }, 0);
    let _socket = std::os::unix::net::UnixListener::bind(a.join("socket")).unwrap();
    let mut w = walk(uid, None);
    w.folder(&a, Rule::Hand, FOLDER_LIMIT).unwrap();
    assert_eq!(w.left, Vec::<String>::new());
    assert_eq!((w.handed, w.removed), (5, 3));
    assert_eq!(mode(&a.join("open")), 0o644);
    assert_eq!(mode(&a.join("setid")), 0o755);
    assert_eq!(mode(&a.join("sub")), 0o1777, "a sticky folder keeps its bits");
    for gone in ["out", "fifo", "socket"] {
        assert!(std::fs::symlink_metadata(a.join(gone)).is_err(), "{gone}");
    }
}

#[test]
fn another_owner_s_file_handed_by_its_group_keeps_its_mode() {
    let (d, uid, gid) = scratch();
    let one = d.path().join("a/one");
    std::fs::set_permissions(&one, std::fs::Permissions::from_mode(0o666)).unwrap();
    let mut w = walk(uid + 1, Some(gid));
    w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT).unwrap();
    assert_eq!((w.handed, w.removed), (4, 0), "the link too");
    assert_eq!(mode(&one), 0o666);
}

#[test]
fn a_mail_spool_file_is_handed_over_with_mode_600() {
    let (d, uid, _) = scratch();
    let one = d.path().join("a/one");
    std::fs::set_permissions(&one, std::fs::Permissions::from_mode(0o660)).unwrap();
    let mut w = walk(uid, None);
    w.folder(&d.path().join("a"), Rule::Mail, FOLDER_LIMIT).unwrap();
    assert_eq!(mode(&one), 0o600);
    assert_eq!(mode(&d.path().join("a/sub")), 0o755);
}

#[test]
fn a_cron_or_at_spool_loses_the_uid_s_files_and_keeps_its_folders() {
    let (d, uid, _) = scratch();
    let a = d.path().join("a");
    let mut w = walk(uid, None);
    w.folder(&a, Rule::Remove, FOLDER_LIMIT).unwrap();
    assert_eq!(w.left, Vec::<String>::new());
    assert_eq!((w.handed, w.removed), (1, 3), "sub handed; one, sub/two and out removed");
    assert!(a.join("sub").is_dir());
    assert!(!a.join("one").exists() && !a.join("sub/two").exists());
    let mut w = walk(uid + 1, None);
    std::fs::write(a.join("other"), "").unwrap();
    w.folder(&a, Rule::Remove, FOLDER_LIMIT).unwrap();
    assert!(a.join("other").exists(), "another uid's crontab stays");
}

#[test]
fn only_another_person_s_account_receives_files() {
    for to in ["root", "nobody", "no-such-user-for-reprise"] {
        assert!(receiver(&remote::account, to, 1001).is_err(), "{to}");
    }
    let id = std::process::Command::new("id").arg("-un").output().expect("id runs");
    let me = String::from_utf8(id.stdout).unwrap();
    let a = remote::account(me.trim_end()).unwrap().expect("this account");
    assert!(receiver(&remote::account, &a.name, a.uid).is_err(), "the account's own files");
    assert_eq!(receiver(&remote::account, &a.name, a.uid + 1), Ok((a.uid, a.gid)));
}

/// Driven from the folder itself: `/tmp` above a scratch folder is not root's alone.
fn give_walk(home: &Path, walk: &mut Walk) -> Result<Flow, Taken> {
    let fd = open_at(
        libc::AT_FDCWD,
        &c_name(home.as_os_str()).unwrap(),
        libc::O_RDONLY | libc::O_DIRECTORY,
    )
    .unwrap();
    let dev = stat(&fd, 0).unwrap().dev;
    let deadline = Instant::now() + Duration::from_secs(60);
    walk.dir(fd, dev, Rule::Give, &mut home.to_path_buf(), 0, deadline)
}

#[test]
fn a_given_home_keeps_its_links_and_loses_set_id_bits_and_write_for_others() {
    let (dir, uid, gid) = scratch();
    let at = |name: &str| dir.path().join(name);
    let set = |p: &Path, mode| {
        std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap()
    };
    std::fs::create_dir(at("shared")).unwrap();
    set(&at("shared"), 0o1777);
    std::fs::write(at("shared/tool"), "").unwrap();
    set(&at("shared/tool"), 0o6777);
    std::os::unix::fs::symlink("/etc/passwd", at("link")).unwrap();
    let fifo = c_name(at("fifo").as_os_str()).unwrap();
    // SAFETY: `fifo` is NUL-terminated.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let mut walk = walk(uid, Some(gid));
    assert!(matches!(give_walk(dir.path(), &mut walk), Ok(Flow::On)));
    assert_eq!((walk.removed, walk.left.len()), (0, 0), "{:?}", walk.left);
    assert!(walk.handed >= 4, "{}", walk.handed);
    assert_eq!(mode(&at("shared")), 0o1755);
    assert_eq!(mode(&at("shared/tool")), 0o755);
    assert_eq!(std::fs::read_link(at("link")).unwrap(), Path::new("/etc/passwd"));
    assert!(at("fifo").exists());
}

#[test]
fn another_person_s_file_in_a_given_home_stays_as_it_is() {
    let (dir, uid, gid) = scratch();
    std::fs::write(dir.path().join("theirs"), "").unwrap();
    let mut walk = walk(uid + 1, Some(gid));
    assert!(give_walk(dir.path(), &mut walk).is_ok());
    assert_eq!((walk.handed, walk.left.len()), (0, 0));
}

#[test]
fn a_home_that_is_root_s_or_under_a_folder_of_others_is_not_given() {
    let root = (0, 0);
    let mut w = walk(1001, None);
    for home in ["/root", "/usr", "/no-such-home-for-reprise"] {
        let told = give_home(Path::new(home), &mut w, root, FOLDER_LIMIT);
        assert!(!told.is_empty(), "{home}");
    }
    let (dir, uid, _) = scratch();
    let mut w = walk(uid, None);
    let told = give_home(dir.path(), &mut w, root, FOLDER_LIMIT);
    assert!(told[0].ends_with("a folder above it is not root's alone"), "{told:?}");
    assert_eq!((told.len(), w.handed), (1, 0));
}

fn give_scratch(home: &Path, walk: &mut Walk, root: (u32, u32), limit: Duration) -> Vec<String> {
    let name = c_name(home.as_os_str()).unwrap();
    let fd = open_at(libc::AT_FDCWD, &name, libc::O_RDONLY | libc::O_DIRECTORY).unwrap();
    let st = stat(&fd, libc::STATX_UID | libc::STATX_GID | libc::STATX_MODE).unwrap();
    give_open(home, fd, &st, walk, root, limit)
}

#[test]
fn a_mode_the_old_uid_sets_while_its_home_is_walked_does_not_stay() {
    let (dir, uid, gid) = scratch();
    let home = dir.path().to_path_buf();
    let opened = {
        let home = home.clone();
        move || {
            std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o777)).unwrap();
            Ok(())
        }
    };
    let mut w = Walk::new(uid, Some(gid), (uid, gid), Box::new(opened));
    let told = give_scratch(&home, &mut w, (uid, gid), FOLDER_LIMIT);
    assert_eq!(told, Vec::<String>::new());
    assert!(w.handed > 0);
    assert_eq!(mode(&home), 0o700);
}

#[test]
fn a_home_whose_walk_stops_goes_to_root_and_why_it_stopped_is_told_first() {
    let (dir, uid, gid) = scratch();
    // Another uid cannot be given anything here, so a home that went to it would be an error.
    let receiver = (uid + 1, gid);
    let mut w = Walk::new(uid, None, receiver, Box::new(|| Ok(())));
    let told = give_scratch(dir.path(), &mut w, (uid, gid), Duration::ZERO);
    assert_eq!(told, [format!("{:?}: stopped after 0 s", dir.path())]);
    let asked = std::cell::Cell::new(0);
    let taken = move || {
        asked.set(asked.get() + 1);
        match asked.get() {
            1 => Ok(()),
            _ => Err(Taken("uid 1001 is in use".into())),
        }
    };
    let mut w = Walk::new(uid, None, receiver, Box::new(taken));
    assert_eq!(give_scratch(dir.path(), &mut w, (uid, gid), FOLDER_LIMIT), ["uid 1001 is in use"]);
    assert_eq!((w.handed, mode(dir.path())), (0, 0o700));
    let mut w = walk(uid, None);
    w.left.push("one of its files".into());
    let told = give_home(dir.path(), &mut w, (0, 0), FOLDER_LIMIT);
    assert_eq!(told.len(), 2);
    assert_eq!(told[1], "one of its files");
}

#[test]
fn a_home_that_is_not_the_account_s_is_refused_before_any_change() {
    let told = lock_home(Path::new("/usr"), 1234, (0, 0)).unwrap_err();
    assert_eq!(told, "\"/usr\": owned by uid 0, not the account's");
}

#[test]
fn each_task_has_a_polkit_action_of_its_own_that_only_its_switch_picks() {
    let policy = include_str!("../../../../data/polkit-1/actions/org.reprise.accounts.policy");
    let actions: Vec<&str> = policy.split("<action ").skip(1).collect();
    let between = |action: &str, before: &str, after: &str| {
        let (_, rest) = action.split_once(before)?;
        Some(rest.split_once(after)?.0.to_string())
    };
    let picked: Vec<_> = (actions.iter())
        .map(|a| {
            let exec = |key: &str| {
                let before = format!("<annotate key=\"org.freedesktop.policykit.exec.{key}\">");
                between(a, &before, "</annotate>").unwrap_or_else(|| panic!("no {key}: {a}"))
            };
            let id = between(a, "id=\"", "\"").expect("an id");
            (id, exec("path"), exec("argv1"))
        })
        .collect();
    let own = |id: &str, switch: &str| (id.to_string(), PATH.to_string(), switch.to_string());
    assert_eq!(
        picked,
        [
            own("org.reprise.accounts.delete", delete::SWITCH),
            own("org.reprise.accounts.remote-log-on", remote::SWITCH),
            own("org.reprise.accounts.add", add::SWITCH),
            own("org.reprise.accounts.switch", switch::SWITCH),
            own("org.reprise.accounts.expire", expire::SWITCH),
        ]
    );
    let message = |a: &str| between(a, "<message>", "</message>").expect("a message");
    let (delete, log_on) = (message(actions[0]), message(actions[1]));
    assert!(delete.contains("files") && !delete.contains("log on"));
    assert!(log_on.contains("log on") && !log_on.contains("files"));
    for a in actions {
        assert!(message(a).contains("$(command_line)"), "names what it is for: {a}");
        assert_eq!(a.matches(">auth_admin<").count(), 3, "asks each time: {a}");
    }
}

#[test]
fn a_crontab_named_after_the_login_goes_whoever_owns_it() {
    let d = tempfile::tempdir().unwrap();
    let spool = d.path();
    std::fs::create_dir(spool.join("crontabs")).unwrap();
    for f in ["sam", "crontabs/sam", "ann", "crontabs/ann"] {
        std::fs::write(spool.join(f), "0 3 * * * true\n").unwrap();
    }
    assert_eq!(remove_crontabs(spool, "sam"), Vec::<String>::new());
    assert!(!spool.join("sam").exists() && !spool.join("crontabs/sam").exists());
    assert!(spool.join("ann").exists() && spool.join("crontabs/ann").exists());
    assert_eq!(remove_crontabs(spool, "sam"), Vec::<String>::new(), "none left is fine");
}

#[test]
fn the_fingerprints_stored_under_a_name_go_and_no_link_is_followed() {
    let d = tempfile::tempdir().unwrap();
    let prints = d.path();
    let print = |login: &str| prints.join(login).join("synaptics/0/7");
    for login in ["sam", "ann"] {
        std::fs::create_dir_all(print(login).parent().unwrap()).unwrap();
        std::fs::write(print(login), "print").unwrap();
    }
    std::os::unix::fs::symlink(prints.join("ann"), prints.join("sam/synaptics/link")).unwrap();
    assert_eq!(remove_prints(prints, "sam"), Ok(()));
    assert!(!prints.join("sam").exists());
    assert!(print("ann").exists());
    assert_eq!(remove_prints(prints, "sam"), Ok(()), "none left is fine");
    assert_eq!(remove_prints(&prints.join("none"), "sam"), Ok(()));
    std::os::unix::fs::symlink(prints.join("ann"), prints.join("sam")).unwrap();
    assert!(remove_prints(prints, "sam").is_err());
    std::os::unix::fs::symlink(prints, prints.join("top")).unwrap();
    assert!(remove_prints(&prints.join("top"), "ann").is_err());
    assert!(print("ann").exists());
}

#[test]
fn a_deleted_home_goes_past_what_stays_and_not_where_a_link_leads() {
    let (d, uid, gid) = scratch();
    let home = d.path().join("a");
    let shut = home.folder("sub/shut");
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    let remove = |uid| {
        let name = c_name(home.as_os_str()).unwrap();
        let fd = open_at(libc::AT_FDCWD, &name, FOLDER).unwrap();
        let st = stat(&fd, libc::STATX_UID | libc::STATX_GID | libc::STATX_MODE).unwrap();
        remove_open(&home, &fd, &st, uid, (st.uid, gid))
    };
    let dir = open_at(libc::AT_FDCWD, &c_name(home.as_os_str()).unwrap(), FOLDER).unwrap();
    let dev = stat(&dir, 0).unwrap().dev;
    assert!(folder_in(&dir, c"sub", dev, 0).is_ok());
    assert!(folder_in(&dir, c"out", dev, 0).is_err(), "a link put in a folder's place");
    for open in [0o755, 0o700] {
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(open)).unwrap();
        assert_eq!(remove(uid + 1).len(), 1, "somebody else's, mode {open:o}");
        assert!(home.join("one").exists());
    }
    assert_eq!(remove(uid), [format!("{shut:?}: Permission denied")]);
    assert_eq!(std::fs::read_dir(&home).unwrap().count(), 1, "one, sub/two and the link went");
    assert_eq!(mode(&home), 0o700);
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(remove(uid), Vec::<String>::new());
    assert!(!home.exists());
    assert!(d.path().join("b/three").exists());
}

/// False off btrfs. `BTRFS_IOC_SUBVOL_CREATE`, whose argument is an fd that it does not read and
/// the name.
fn subvolume(at: &Path) -> bool {
    let parent = c_name(at.parent().unwrap().as_os_str()).unwrap();
    let parent = open_at(libc::AT_FDCWD, &parent, FOLDER).unwrap();
    let mut arg = [0u8; 4096];
    let name = at.file_name().unwrap().as_bytes();
    arg[8..8 + name.len()].copy_from_slice(name);
    // SAFETY: the call reads the 4096 bytes of `arg`; `parent` is open.
    unsafe { libc::ioctl(parent.as_raw_fd(), 0x5000_940e, arg.as_ptr()) == 0 }
}

fn mount(at: &Path) {
    let at = c_name(at.as_os_str()).unwrap();
    let kind = c"tmpfs".as_ptr();
    // SAFETY: each name is NUL-terminated, and tmpfs takes no data.
    cvt(unsafe { libc::mount(kind, at.as_ptr(), kind, 0, std::ptr::null()) }).unwrap();
}

fn unmount(at: &Path) {
    let at = c_name(at.as_os_str()).unwrap();
    // SAFETY: `at` is NUL-terminated.
    cvt(unsafe { libc::umount(at.as_ptr()) }).unwrap();
}

#[test]
fn a_home_on_a_drive_or_a_subvolume_of_its_own_is_kept_given_and_deleted() {
    if !reprisebus::testsession::alone_with_mounts() {
        return;
    }
    const ROOT: (u32, u32) = (0, 0);
    // Its own root folder, as only root may change what is above a home. Often a btrfs, unlike /tmp.
    let d = tempfile::tempdir_in("/var/tmp").unwrap();
    let outside = std::fs::File::open("/").unwrap();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::chroot(d.path()).unwrap();
    std::env::set_current_dir("/").unwrap();
    let home = Path::new("/home/sam");
    std::fs::create_dir("/home").unwrap();
    let fill = |folder: &Path| {
        folder.file("a/b/c", "");
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    for kind in ["folder", "drive", "subvolume"] {
        for way in ["keep", "give", "delete"] {
            match kind {
                "subvolume" if !subvolume(home) => {
                    eprintln!("skipped: no btrfs at /var/tmp");
                    break;
                }
                "subvolume" => {}
                _ => std::fs::create_dir(home).unwrap(),
            }
            if kind == "drive" {
                mount(home);
            }
            fill(home);
            let left = match way {
                "keep" => lock_home(home, 0, ROOT).err().into_iter().collect(),
                "give" => {
                    let mut walk = Walk::new(0, None, ROOT, Box::new(|| Ok(())));
                    let left = give_home(home, &mut walk, ROOT, HOME_LIMIT);
                    assert_eq!(walk.handed, 3, "{kind}");
                    left
                }
                _ => remove_home(home, 0, ROOT),
            };
            assert_eq!(left, Vec::<String>::new(), "{kind} {way}");
            if way == "delete" {
                assert_eq!(home.exists(), kind == "drive", "a mount point stays");
            } else {
                assert!(home.join("a/b/c").exists());
            }
            if home.exists() {
                assert_eq!(mode(home), 0o700, "{kind} {way}");
                let files = std::fs::read_dir(home).unwrap().count();
                assert_eq!(files, if way == "delete" { 0 } else { 1 });
            }
            if kind == "drive" {
                unmount(home);
            }
            let _ = std::fs::remove_dir_all(home);
        }
    }
    fill(home);
    let inside = home.folder("a/drive");
    mount(&inside);
    fill(&inside);
    let told = format!("{inside:?}: {ELSEWHERE}");
    assert_eq!(remove_home(home, 0, ROOT), [told]);
    assert!(inside.join("a/b/c").exists() && !home.join("a/b").exists());
    assert_eq!(mode(home), 0o700, "what stays is root's alone");
    unmount(&inside);
    std::os::unix::fs::symlink(home, "/home/ann").unwrap();
    assert_eq!(remove_home(Path::new("/home/ann"), 0, ROOT).len(), 1);
    assert!(inside.exists(), "a home that is a link is not followed");
    // Back out, where the drop of `d` finds it.
    // SAFETY: `outside` is open.
    cvt(unsafe { libc::fchdir(outside.as_raw_fd()) }).unwrap();
    std::os::unix::fs::chroot(".").unwrap();
}
