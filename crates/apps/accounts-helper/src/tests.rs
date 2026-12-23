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
