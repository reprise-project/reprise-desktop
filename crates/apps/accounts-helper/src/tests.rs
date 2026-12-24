use super::*;
use std::os::unix::fs::MetadataExt;

fn args(a: &[&str]) -> Vec<OsString> {
    a.iter().map(OsString::from).collect()
}

#[test]
fn an_order_round_trips_through_its_command_line() {
    for order in [
        Order {
            uid: 1001,
            gid: Some(1002),
            home: Some("/srv/-sam".into()),
            login: Some("sam.b_1-x".into()),
        },
        Order {
            uid: 59999,
            gid: None,
            home: None,
            login: None,
        },
    ] {
        assert_eq!(Task::parse(&order.args()), Ok(Task::HandOver(order)));
    }
    assert_eq!(
        Order {
            uid: 1001,
            gid: None,
            home: None,
            login: None,
        }
        .args(),
        args(&["--hand-over", "1001", "-", "-", "-"])[..]
    );
}

#[test]
fn a_task_runs_only_under_its_own_switch() {
    for bad in [
        &[][..],
        &["1001", "-", "-", "-"],
        &["mia", "on"],
        &["--hand-over", "mia", "on"],
        &["--add", "mia", "on"],
        &["--remote-log-on", "mia", "standard", "keep", "Mia"],
        &["--remote-log-on", "1001", "-", "-", "-"],
        &["--expire", "mia", "on"],
        &["--hand-over=1001", "-", "-", "-"],
        &["--Hand-Over", "1001", "-", "-", "-"],
        &["-", "--hand-over", "1001", "-", "-", "-"],
    ] {
        assert!(Task::parse(&args(bad)).is_err(), "{bad:?} is refused");
    }
}

#[test]
fn ids_outside_people_s_accounts_and_odd_spellings_are_refused() {
    for bad in [
        ["0", "-", "-", "-"],
        ["999", "-", "-", "-"],
        ["60000", "-", "-", "-"],
        ["4294967295", "-", "-", "-"],
        ["+1001", "-", "-", "-"],
        ["1001 ", "-", "-", "-"],
        ["", "-", "-", "-"],
        ["-", "-", "-", "-"],
        ["1001", "0", "-", "-"],
        ["1001", "100", "-", "-"],
        ["1001", "", "-", "-"],
        ["1001", "-", "", "-"],
        ["1001", "-", "home/sam", "-"],
        ["1001", "-", "/", "-"],
        ["1001", "-", "/srv/../etc", "-"],
        ["1001", "-", "/srv/./sam", "-"],
        ["1001", "-", "/srv//sam", "-"],
        ["1001", "-", "/home/sam/", "-"],
    ] {
        assert!(Order::parse(&args(&bad)).is_err(), "{bad:?} is refused");
    }
    assert!(
        Order::parse(&args(&["1001", "-", "-"])).is_err(),
        "three arguments"
    );
    assert!(
        Order::parse(&args(&["1001", "-", "-", "-", "/tmp"])).is_err(),
        "the folders walked are the helper's own"
    );
    for login in [
        "",
        "/",
        "a/b",
        ".",
        "..",
        "-sam",
        "sam ",
        "sam$",
        "s\u{e9}",
        &"a".repeat(33),
    ] {
        assert!(
            Order::parse(&args(&["1001", "-", "-", login])).is_err(),
            "login {login:?} is refused"
        );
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
fn walk(uid: u32, gid: Option<u32>) -> Walk {
    // SAFETY: getuid and getgid cannot fail.
    let me = unsafe { (libc::getuid(), libc::getgid()) };
    Walk::new(uid, gid, me, Box::new(|| Ok(())))
}

/// A scratch folder holding `a/one`, `a/sub/two` and a link `a/out` to `b`, which holds `three`;
/// and the uid and gid those files have.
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
    w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT)
        .unwrap();
    assert_eq!(w.left, Vec::<String>::new());
    assert_eq!(
        (w.handed, w.removed),
        (3, 1),
        "one, sub and sub/two handed, the link removed, b/three untouched"
    );
    assert!(!d.path().join("a/out").exists());
    assert!(d.path().join("b/three").exists());
    let mut w = walk(uid + 1, None);
    w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT)
        .unwrap();
    assert_eq!(w.handed, 0, "another uid's files are left");
}

#[test]
fn the_group_is_handed_over_only_when_given() {
    let (d, uid, gid) = scratch();
    let mut w = walk(uid + 1, Some(gid));
    w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT)
        .unwrap();
    assert_eq!(w.handed, 4);
    let mut w = walk(uid + 1, Some(gid + 1));
    w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT)
        .unwrap();
    assert_eq!(w.handed, 0);
}

#[test]
fn a_shared_folder_that_is_a_link_or_missing_is_skipped() {
    let (d, uid, _) = scratch();
    let link = d.path().join("link");
    std::os::unix::fs::symlink(d.path().join("b"), &link).unwrap();
    let mut w = walk(uid, None);
    w.folder(&link, Rule::Hand, FOLDER_LIMIT).unwrap();
    w.folder(&d.path().join("gone"), Rule::Hand, FOLDER_LIMIT)
        .unwrap();
    w.folder(&d.path().join("b/three"), Rule::Hand, FOLDER_LIMIT)
        .unwrap();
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
    let mut w = Walk::new(
        uid,
        None,
        me,
        Box::new(|| Err(Taken("uid 1001 is in use".into()))),
    );
    assert_eq!(
        w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT),
        Err(Taken("uid 1001 is in use".into()))
    );
    assert_eq!(w.handed, 0, "nothing changed once taken");
}

#[test]
fn a_folder_that_cannot_be_read_is_told_with_its_name_escaped() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (d, uid, _) = scratch();
    let shut = d.path().join("a/sub/\u{202e}gpj.\nsh");
    std::fs::create_dir(&shut).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    let mut w = walk(uid, None);
    w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT)
        .unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    let parent = d.path().join("a/sub").display().to_string();
    assert_eq!(
        w.left,
        [format!(
            "\"{parent}/\\u{{202e}}gpj.\\nsh\": Permission denied"
        )],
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
    assert!(
        told.ends_with("a folder above it is not root's alone"),
        "{told}"
    );
}

/// The mode of `p`, not following a link.
fn mode(p: &Path) -> u32 {
    std::fs::symlink_metadata(p).unwrap().mode() & 0o7777
}

#[test]
fn a_handed_file_loses_write_for_others_and_a_fifo_and_socket_are_removed() {
    use std::os::unix::fs::PermissionsExt;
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
    assert_eq!(
        mode(&a.join("sub")),
        0o1777,
        "a sticky folder keeps its bits"
    );
    for gone in ["out", "fifo", "socket"] {
        assert!(std::fs::symlink_metadata(a.join(gone)).is_err(), "{gone}");
    }
}

#[test]
fn another_owner_s_file_handed_by_its_group_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let (d, uid, gid) = scratch();
    let one = d.path().join("a/one");
    std::fs::set_permissions(&one, std::fs::Permissions::from_mode(0o666)).unwrap();
    let mut w = walk(uid + 1, Some(gid));
    w.folder(&d.path().join("a"), Rule::Hand, FOLDER_LIMIT)
        .unwrap();
    assert_eq!((w.handed, w.removed), (4, 0), "the link too");
    assert_eq!(mode(&one), 0o666);
}

#[test]
fn a_mail_spool_file_is_handed_over_with_mode_600() {
    use std::os::unix::fs::PermissionsExt;
    let (d, uid, _) = scratch();
    let one = d.path().join("a/one");
    std::fs::set_permissions(&one, std::fs::Permissions::from_mode(0o660)).unwrap();
    let mut w = walk(uid, None);
    w.folder(&d.path().join("a"), Rule::Mail, FOLDER_LIMIT)
        .unwrap();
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
    assert_eq!(
        (w.handed, w.removed),
        (1, 3),
        "sub handed; one, sub/two and out removed"
    );
    assert!(a.join("sub").is_dir());
    assert!(!a.join("one").exists() && !a.join("sub/two").exists());
    let mut w = walk(uid + 1, None);
    std::fs::write(a.join("other"), "").unwrap();
    w.folder(&a, Rule::Remove, FOLDER_LIMIT).unwrap();
    assert!(a.join("other").exists(), "another uid's crontab stays");
}

fn give(uid: u32, gid: u32, home: &str, to: &str) -> Result<Task, String> {
    let (uid, gid) = (uid.to_string(), gid.to_string());
    Task::parse(&args(&[GIVE, &uid, &gid, home, "sam", to]))
}

#[test]
fn files_are_given_only_with_a_home_and_a_plain_receiver() {
    let task = give(1001, 1001, "/home/sam", "mia").unwrap();
    let Task::Give(g) = &task else {
        panic!("{task:?}")
    };
    assert_eq!((g.to.as_str(), g.order.uid), ("mia", 1001));
    assert_eq!(Task::parse(&g.args()), Ok(task.clone()));
    for (home, to) in [
        ("-", "mia"),
        ("/srv/../root", "mia"),
        ("/home/sam", "-"),
        ("/home/sam", ""),
        ("/home/sam", "mia:0"),
    ] {
        assert!(give(1001, 1001, home, to).is_err(), "{home} {to}");
    }
    assert!(give(0, 1001, "/root", "mia").is_err());
}

#[test]
fn only_another_person_s_account_receives_files() {
    for to in ["root", "nobody", "no-such-user-for-reprise"] {
        assert!(receiver(to, 1001).is_err(), "{to}");
    }
}

/// A home the test may walk: `/tmp` above a scratch folder is not root's alone, so the walk is
/// driven from the folder itself.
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
    assert_eq!(
        std::fs::read_link(at("link")).unwrap(),
        Path::new("/etc/passwd")
    );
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
    assert!(
        told[0].ends_with("a folder above it is not root's alone"),
        "{told:?}"
    );
    assert_eq!((told.len(), w.handed), (1, 0));
}

/// Gives the scratch folder `home`, which a test cannot have under folders of root's alone.
fn give_scratch(home: &Path, walk: &mut Walk, root: (u32, u32), limit: Duration) -> Vec<String> {
    let name = c_name(home.as_os_str()).unwrap();
    let fd = open_at(libc::AT_FDCWD, &name, libc::O_RDONLY | libc::O_DIRECTORY).unwrap();
    let st = stat(&fd, libc::STATX_UID | libc::STATX_GID | libc::STATX_MODE).unwrap();
    give_open(home, fd, &st, walk, root, limit)
}

#[test]
fn a_mode_the_old_uid_sets_while_its_home_is_walked_does_not_stay() {
    use std::os::unix::fs::PermissionsExt;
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
    assert_eq!(
        give_scratch(dir.path(), &mut w, (uid, gid), FOLDER_LIMIT),
        ["uid 1001 is in use"]
    );
    assert_eq!((w.handed, mode(dir.path())), (0, 0o700));
    let mut w = walk(uid, None);
    w.left.push("one of its files".into());
    let told = give_home(dir.path(), &mut w, (0, 0), FOLDER_LIMIT);
    assert_eq!(told.len(), 2);
    assert_eq!(told[1], "one of its files");
}

#[test]
fn a_mode_is_set_through_a_reopened_descriptor_too() {
    use std::os::unix::fs::PermissionsExt;
    let (d, _, _) = scratch();
    let one = d.path().join("a/one");
    std::fs::set_permissions(&one, std::fs::Permissions::from_mode(0o666)).unwrap();
    let name = std::ffi::CString::new(one.as_os_str().as_bytes()).unwrap();
    let fd = open_at(libc::AT_FDCWD, &name, libc::O_PATH | libc::O_NOFOLLOW).unwrap();
    chmod_reopened(&fd, 0o640).unwrap();
    assert_eq!(mode(&one), 0o640);
}

#[test]
fn a_home_that_is_not_the_account_s_is_refused_before_any_change() {
    // SAFETY: geteuid cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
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
            own("org.reprise.accounts.hand-over", HAND_OVER),
            own("org.reprise.accounts.remote-log-on", remote::SWITCH),
            own("org.reprise.accounts.add", add::SWITCH),
            own("org.reprise.accounts.give-files", GIVE),
            own("org.reprise.accounts.switch", switch::SWITCH),
            own("org.reprise.accounts.expire", expire::SWITCH),
        ]
    );
    let message = |a: &str| between(a, "<message>", "</message>").expect("a message");
    let (hand_over, log_on) = (message(actions[0]), message(actions[1]));
    assert!(hand_over.contains("files") && !hand_over.contains("log on"));
    assert!(log_on.contains("log on") && !log_on.contains("files"));
    assert!(
        log_on.contains("$(command_line)"),
        "names the account, on or off"
    );
    for a in actions {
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
    assert_eq!(
        remove_crontabs(spool, "sam"),
        Vec::<String>::new(),
        "none left is fine"
    );
    assert_eq!(name_free("root").ok(), Some(false));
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
    assert!(print("ann").exists(), "another account's stay");
    assert_eq!(remove_prints(prints, "sam"), Ok(()), "none left is fine");
    assert_eq!(remove_prints(&prints.join("none"), "sam"), Ok(()));
    std::os::unix::fs::symlink(prints.join("ann"), prints.join("sam")).unwrap();
    assert!(remove_prints(prints, "sam").is_err());
    std::os::unix::fs::symlink(prints, prints.join("top")).unwrap();
    assert!(remove_prints(&prints.join("top"), "ann").is_err());
    assert!(print("ann").exists());
}
