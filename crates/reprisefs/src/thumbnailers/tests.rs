use super::*;
use std::os::unix::fs::PermissionsExt;

fn entry(exec: &str, mimes: &str) -> String {
    format!("[Thumbnailer Entry]\nTryExec=/bin/sh\nExec={exec}\nMimeType={mimes}\n")
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().unwrap();
    wr.write_image_data(&vec![0x80; (w * h * 4) as usize]).unwrap();
    wr.finish().unwrap();
    out
}

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// For a run that is to finish: at idle priority on a busy machine a short script can take seconds.
pub(crate) const PLENTY: Duration = Duration::from_secs(60);

fn runner(dir: &Path, deadline: Duration) -> Runner {
    Runner::new(dir, deadline, Jail::Bare)
}

#[test]
fn exec_splits_without_a_shell_and_substitutes_the_field_codes() {
    let t = Thumbnailer::parse(
        &entry(r#"thumb -s %s --uri=%u "%i" %o 100%% %f "a \"b\" $HOME;`x`""#, "application/pdf;"),
        "t",
    )
    .unwrap();
    let argv = t.argv(Path::new("/home/u/My Docs/a#1.pdf"), Path::new("/run/out.png"), 256);
    assert_eq!(
        argv,
        [
            "thumb",
            "-s",
            "256",
            "--uri=file:///home/u/My%20Docs/a%231.pdf",
            "/home/u/My Docs/a#1.pdf",
            "/run/out.png",
            "100%",
            r#"a "b" $HOME;`x`"#,
        ]
        .map(OsString::from)
    );
}

#[test]
fn an_entry_needs_exec_and_a_mime_type() {
    assert!(Thumbnailer::parse("[Thumbnailer Entry]\nMimeType=a/b;\n", "t").is_none());
    assert!(Thumbnailer::parse("[Thumbnailer Entry]\nExec=x %i\n", "t").is_none());
    assert!(Thumbnailer::parse("[Desktop Entry]\nExec=x\nMimeType=a/b;\n", "t").is_none());
    let t = Thumbnailer::parse(&entry("x %i %o", "Video/MP4;video/*;"), "t").unwrap();
    assert_eq!(t.mimes, ["video/mp4", "video/*"]);
}

#[test]
fn an_exact_type_beats_a_wildcard_and_an_earlier_folder_wins() {
    let home = tempfile::tempdir().unwrap();
    let sys = tempfile::tempdir().unwrap();
    let w = |dir: &Path, name: &str, text: String| std::fs::write(dir.join(name), text).unwrap();
    w(sys.path(), "evince.thumbnailer", entry("evince %i %o", "application/pdf;"));
    w(sys.path(), "anyvideo.thumbnailer", entry("vid %i %o", "video/*;"));
    w(sys.path(), "mp4.thumbnailer", entry("mp4 %i %o", "video/mp4;"));
    w(sys.path(), "fonts.thumbnailer", entry("sysfont %i %o", "font/ttf;"));
    w(home.path(), "fonts.thumbnailer", entry("myfont %i %o", "font/otf;"));
    w(home.path(), "b.thumbnailer", entry("mine %i %o", "application/pdf;"));
    w(
        sys.path(),
        "reprise-docview.thumbnailer",
        entry("ours %i %o", "application/pdf;application/x-ours;"),
    );
    w(sys.path(), "papers.thumbnailer", entry("papers %i %o", "application/x-ours;"));
    w(home.path(), "gone.thumbnailer", {
        "[Thumbnailer Entry]\nTryExec=/nonexistent/x\nExec=x %i\nMimeType=image/x-xcf;\n".into()
    });
    w(home.path(), "notes.txt", entry("no %i", "text/plain;"));
    let all = Thumbnailers::load(&[home.path().into(), sys.path().into()]);
    let program =
        |mime: &str| all.for_mime(mime).map(|t| crate::apps::exec_argv(&t.exec)[0].clone());
    assert_eq!(program("application/pdf").as_deref(), Some("mine"));
    assert_eq!(
        program("application/x-ours").as_deref(),
        Some("ours"),
        "Reprise's own comes first in its folder"
    );
    assert_eq!(program("video/mp4").as_deref(), Some("mp4"));
    assert_eq!(program("VIDEO/WEBM").as_deref(), Some("vid"));
    assert_eq!(program("font/otf").as_deref(), Some("myfont"));
    assert_eq!(program("font/ttf"), None, "the user's fonts.thumbnailer hides it");
    assert_eq!(program("image/x-xcf"), None, "its TryExec is not installed");
    assert_eq!(program("text/plain"), None);
}

#[test]
fn a_thumbnailer_runs_at_idle_priority_and_its_png_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = dir.path().join("fixture.png");
    std::fs::write(&fixture, png(40, 30)).unwrap();
    let nice = dir.path().join("nice");
    let fake = script(
        dir.path(),
        "fake.sh",
        &format!(
            "cut -d' ' -f19 /proc/$$/stat > '{}'\n[ \"$3\" = 128 ] && cp '{}' \"$2\"",
            nice.display(),
            fixture.display()
        ),
    );
    let t =
        Thumbnailer::parse(&entry(&format!("{} %i %o %s", fake.display()), "a/b"), "f").unwrap();
    let input = dir.path().join("doc.pdf");
    std::fs::write(&input, b"%PDF").unwrap();
    let r = runner(dir.path(), PLENTY);
    assert_eq!(r.run(&t, &input, 128), Ok(png(40, 30)));
    assert_eq!(std::fs::read_to_string(&nice).unwrap().trim(), "19");
    let left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("reprise-thumbnailer-") && !n.ends_with(".lock"))
        .collect();
    assert!(left.is_empty(), "the scratch folder goes: {left:?}");
}

#[test]
fn a_run_gets_none_of_this_programs_environment() {
    let dir = tempfile::tempdir().unwrap();
    let env = dir.path().join("env");
    let fake = script(dir.path(), "f.sh", &format!("env >'{}'", env.display()));
    let t = Thumbnailer::parse(&entry(&format!("{} %i %o", fake.display()), "a/b"), "f").unwrap();
    let _ = runner(dir.path(), PLENTY).run(&t, Path::new("/home/u/a.pdf"), 128);
    let env = std::fs::read_to_string(env).unwrap();
    assert!(env.contains("PATH="), "{env}");
    assert!(std::env::var_os("HOME").is_some() && !env.contains("HOME="), "{env}");
}

#[test]
fn no_png_a_bad_png_or_a_failing_exit_is_a_failure() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("doc.pdf");
    std::fs::write(&input, b"%PDF").unwrap();
    let r = runner(dir.path(), PLENTY);
    let huge = dir.path().join("huge.png");
    std::fs::write(&huge, png(MAX_SIDE + 1, 1)).unwrap();
    let good = dir.path().join("good.png");
    std::fs::write(&good, png(2, 2)).unwrap();
    for (name, body) in [
        ("none.sh", "exit 0".to_string()),
        ("text.sh", "echo hello > \"$2\"".into()),
        ("huge.sh", format!("cp '{}' \"$2\"", huge.display())),
        ("exit.sh", format!("cp '{}' \"$2\"; exit 3", good.display())),
    ] {
        let fake = script(dir.path(), name, &body);
        let t =
            Thumbnailer::parse(&entry(&format!("{} %i %o", fake.display()), "a/b"), name).unwrap();
        assert!(matches!(r.run(&t, &input, 128), Err(RunError::Failed(_))), "{name}");
    }
}

#[test]
fn a_run_that_never_starts_is_no_failure_and_a_program_that_cannot_load_runs_once() {
    let dir = tempfile::tempdir().unwrap();
    let ran = dir.path().join("ran");
    let fake = script(dir.path(), "f.sh", &format!("echo ran >>'{}'; exit 127", ran.display()));
    let run = |r: &Runner, exec: &Path| {
        let exec = entry(&format!("{} %i %o", exec.display()), "a/b");
        r.run(&Thumbnailer::parse(&exec, "f").unwrap(), Path::new("/home/u/a.pdf"), 128)
    };
    let not_run = |got: Result<Vec<u8>, RunError>| matches!(got, Err(RunError::NotRun(_)));
    let mut r = runner(dir.path(), PLENTY);
    assert!(not_run(run(&r, &dir.path().join("gone"))));
    r.scratch = dir.path().join("none");
    assert!(not_run(run(&r, &fake)));
    r.scratch = dir.path().to_path_buf();
    let next = Scratch::new(dir.path()).unwrap().0.to_str().unwrap().to_owned();
    let (name, n) = next.rsplit_once('-').unwrap();
    for left in 1..100 {
        std::fs::create_dir(format!("{name}-{}", n.parse::<u64>().unwrap() + left)).unwrap();
    }
    for _ in 0..2 {
        assert!(not_run(run(&r, &fake)));
    }
    assert_eq!(std::fs::read_to_string(&ran).unwrap(), "ran\n");
}

#[test]
fn past_the_deadline_the_whole_process_group_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let fake = script(
        dir.path(),
        "hang.sh",
        &format!("sleep 60 &\necho $! > '{}'\nwait", pid_file.display()),
    );
    let t =
        Thumbnailer::parse(&entry(&format!("{} %i %o", fake.display()), "a/b"), "hang").unwrap();
    // On a busy machine the script may not reach its sleep in time; each such run doubles the
    // deadline.
    let mut deadline = Duration::from_millis(300);
    let pid: i32 = loop {
        assert!(deadline < DEADLINE, "the script never started its sleep");
        let r = runner(dir.path(), deadline);
        let asked = Instant::now();
        assert_eq!(r.run(&t, Path::new("/home/u/a.mp4"), 128), Err(RunError::TimedOut));
        assert!(asked.elapsed() < deadline + Duration::from_secs(3), "{:?}", asked.elapsed());
        let written = std::fs::read_to_string(&pid_file).ok();
        if let Some(pid) = written.and_then(|p| p.trim().parse().ok()) {
            break pid;
        }
        deadline *= 2;
    };
    let end = Instant::now() + Duration::from_secs(5);
    let gone = loop {
        let state = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok();
        // Killed and waiting to be reaped counts as gone.
        if state.is_none_or(|s| s.rsplit(") ").next().is_some_and(|r| r.starts_with('Z'))) {
            break true;
        }
        if Instant::now() > end {
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(gone, "the backgrounded sleep {pid} is killed with its group");
}

#[test]
fn with_every_slot_taken_nothing_runs() {
    let dir = tempfile::tempdir().unwrap();
    let ran = dir.path().join("ran");
    let fake = script(dir.path(), "f.sh", &format!("touch '{}'", ran.display()));
    let t = Thumbnailer::parse(&entry(&format!("{} %i %o", fake.display()), "a/b"), "f").unwrap();
    let held: Vec<Locked> = (0..SLOTS)
        .map(|n| {
            let f = std::fs::File::create(dir.path().join(format!("reprise-thumbnailer-{n}.lock")))
                .unwrap();
            Locked::try_new(f, libc::LOCK_EX).expect("the slot is free")
        })
        .collect();
    let r = runner(dir.path(), Duration::from_millis(200));
    assert_eq!(r.run(&t, Path::new("/home/u/a.pdf"), 128), Err(RunError::Busy));
    assert!(!ran.exists());
    drop(held);
    let r = runner(dir.path(), PLENTY);
    assert!(matches!(r.run(&t, Path::new("/home/u/a.pdf"), 128), Err(RunError::Failed(_))));
    assert!(ran.exists(), "it runs once a slot frees");
}

#[test]
fn without_bubblewrap_there_is_no_jail() {
    let dir = tempfile::tempdir().unwrap();
    script(dir.path(), "systemd-run", "true");
    assert_eq!(Jail::find(Some(dir.path().as_os_str())), None);
    script(dir.path(), "bwrap", "true");
    assert!(Jail::find(Some(dir.path().as_os_str())).is_some());
}

#[test]
fn a_jailed_thumbnailer_sees_only_its_input_and_output_and_no_network() {
    let dir = tempfile::tempdir().unwrap();
    let Some(jail) = bwrap_jail(dir.path()) else { return };
    let r = Runner::new(dir.path(), PLENTY, jail);
    let host_net = std::fs::read_link("/proc/self/ns/net").unwrap();
    let secret = dir.path().join("secret");
    std::fs::write(&secret, "x").unwrap();
    let escaped = dir.path().join("escaped");
    let input = dir.path().join("doc.pdf");
    std::fs::write(&input, png(4, 4)).unwrap();
    let fake = script(
        dir.path(),
        "jail.sh",
        &format!(
            "touch '{escaped}' 2>/dev/null\n\
             [ -e '{secret}' ] && exit 10\n\
             [ \"$(readlink /proc/self/ns/net)\" = '{net}' ] && exit 11\n\
             [ \"$$\" -lt 10 ] || exit 12\n\
             grep -qz '^HOME=' /proc/1/environ && exit 13\n\
             unshare -U true 2>/dev/null && exit 14\n\
             grep -q '^Seccomp:.2$' /proc/self/status || exit 15\n\
             cp \"$1\" \"$2\"",
            escaped = escaped.display(),
            secret = secret.display(),
            net = host_net.display(),
        ),
    );
    let t = Thumbnailer::parse(&entry(&format!("{} %i %o", fake.display()), "a/b"), "j").unwrap();
    assert_eq!(r.run(&t, &input, 128), Ok(png(4, 4)));
    assert!(!escaped.exists(), "nothing outside the output is written");
}

/// A jail of shell scripts standing in for systemd-run and bubblewrap: bwrap fails on any
/// argument holding `refuse`, else both run what follows their `--`.
fn fake_jail(dir: &Path, refuse: &str) -> Jail {
    let skip = "while [ \"$1\" != -- ]; do shift; done; shift; exec \"$@\"";
    Jail::Bwrap {
        systemd_run: script(dir, "systemd-run", skip),
        bwrap: script(
            dir,
            "bwrap",
            &format!("for a; do case \"$a\" in *{refuse}*) exit 1;; esac; done\n{skip}"),
        ),
    }
}

#[test]
fn a_jail_probe_that_times_out_is_tried_again_at_the_next_run() {
    let dir = tempfile::tempdir().unwrap();
    let ran = dir.path().join("ran");
    let fake = script(dir.path(), "f.sh", &format!("touch '{}'", ran.display()));
    let t = Thumbnailer::parse(&entry(&format!("{} %i %o", fake.display()), "a/b"), "f").unwrap();
    let input = dir.path().join("a.pdf");
    std::fs::write(&input, b"%PDF").unwrap();
    let slow = dir.path().join("slow");
    let skip = "while [ \"$1\" != -- ]; do shift; done; shift; exec \"$@\"";
    let first_slow = format!(
        "[ -e '{slow}' ] || {{ touch '{slow}'; exec sleep 5; }}\n{skip}",
        slow = slow.display()
    );
    let jail = Jail::Bwrap {
        systemd_run: script(dir.path(), "systemd-run", &first_slow),
        bwrap: script(dir.path(), "bwrap", skip),
    };
    let mut r = Runner::new(dir.path(), Duration::from_millis(500), jail);
    assert_eq!(r.run(&t, &input, 128), Err(RunError::TimedOut));
    assert!(!ran.exists());
    r.deadline = PLENTY;
    assert!(matches!(r.run(&t, &input, 128), Err(RunError::Failed(_))));
    assert!(ran.exists(), "the second run probes again and runs the thumbnailer");
}

#[test]
fn a_jail_that_does_not_start_runs_nothing_until_a_later_test_of_it_passes() {
    let dir = tempfile::tempdir().unwrap();
    let ran = dir.path().join("ran");
    let fake = script(dir.path(), "f.sh", &format!("touch '{}'", ran.display()));
    let t = Thumbnailer::parse(&entry(&format!("{} %i %o", fake.display()), "a/b"), "f").unwrap();
    let input = dir.path().join("a.pdf");
    std::fs::write(&input, b"%PDF").unwrap();
    let r = Runner::new(dir.path(), PLENTY, fake_jail(dir.path(), "--unshare-all"));
    assert!(matches!(r.run(&t, &input, 128), Err(RunError::NoJail(_))));
    fake_jail(dir.path(), "unbindable");
    assert!(matches!(r.run(&t, &input, 128), Err(RunError::NoJail(_))));
    assert!(!ran.exists(), "the thumbnailer never ran");
    if let Some(Err((at, _))) = r.starts.lock().unwrap().as_mut() {
        *at = at.checked_sub(TEST_AGAIN).unwrap();
    }
    assert!(matches!(r.run(&t, &input, 128), Err(RunError::Failed(_))));
    assert!(ran.exists());
}

#[test]
fn a_file_the_jail_cannot_bind_is_not_marked_failed_and_a_failing_thumbnailer_is() {
    let dir = tempfile::tempdir().unwrap();
    let fake = script(dir.path(), "f.sh", "exit 3");
    let t = Thumbnailer::parse(&entry(&format!("{} %i %o", fake.display()), "a/b"), "f").unwrap();
    let r = Runner::new(dir.path(), PLENTY, fake_jail(dir.path(), "unbindable"));
    let unbindable = dir.path().join("unbindable.pdf");
    let plain = dir.path().join("plain.pdf");
    for p in [&unbindable, &plain] {
        std::fs::write(p, b"%PDF").unwrap();
    }
    assert!(matches!(r.run(&t, &unbindable, 128), Err(RunError::NoJail(_))));
    assert!(matches!(r.run(&t, &plain, 128), Err(RunError::Failed(_))));
}

#[test]
fn the_jail_shares_only_the_system_the_input_and_the_scratch_folder() {
    let jail =
        Jail::Bwrap { bwrap: "/usr/bin/bwrap".into(), systemd_run: "/usr/bin/systemd-run".into() };
    let (input, scratch) = ("/home/u/Videos/a.mp4", "/run/user/1000/reprise-thumb-1");
    let helper = "/home/u/build/reprise-decode";
    let helpers = [helper.into(), "/usr/bin/reprise-decode".into()];
    let argv =
        jail.wrap(vec!["true".into()], &helpers, Path::new(input), Path::new(scratch), 3).unwrap();
    let args: Vec<&str> = argv.iter().map(|a| a.to_str().unwrap()).collect();
    for flag in [
        "--unshare-all",
        "--unshare-user",
        "--disable-userns",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
    ] {
        assert!(args.contains(&flag), "{flag}");
    }
    let after = |flag: &str| -> Vec<&str> {
        (args.windows(2).filter(|w| w[0] == flag)).map(|w| w[1]).collect()
    };
    assert_eq!(after("--bind"), [scratch], "the one writable bind");
    let system = ["/usr", "/bin", "/sbin", "/lib", "/lib64", "/lib32"];
    let bound = after("--ro-bind");
    assert!(bound.contains(&helper), "a helper outside /usr: {bound:?}");
    for from in bound {
        assert!(from == input || from == helper || system.contains(&from), "{from}");
    }
    let tried = after("--ro-bind-try");
    assert!(tried.contains(&"/opt"), "programs installed in /opt: {tried:?}");
    for from in tried {
        assert!(
            from.starts_with("/etc/") || ["/opt", "/var/cache/fontconfig"].contains(&from),
            "{from}"
        );
    }
    let set = after("--setenv");
    assert!(set.iter().all(|v| ["PATH", "HOME", "LANG", "LC_ALL"].contains(v)), "{set:?}");
    let home = args.windows(3).find(|w| w[0] == "--setenv" && w[1] == "HOME");
    assert_eq!(home.map(|w| w[2]), Some(scratch));
}

#[test]
fn the_jails_filter_refuses_the_calls_it_names_and_lets_the_others_through() {
    let decide =
        |call, first| seccomp::decide(&refused(), seccomp::nr(call), [first as u64, 0, 0, 0, 0, 0]);
    for (call, first) in [
        (libc::SYS_bpf, 0),
        (libc::SYS_keyctl, 0),
        (libc::SYS_mount, 0),
        (libc::SYS_socket, libc::AF_VSOCK),
        (libc::SYS_socket, libc::AF_ALG),
    ] {
        let refused = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
        assert_eq!(decide(call, first), refused, "call {call} {first}");
    }
    for (call, first) in [(libc::SYS_openat, libc::AF_ALG), (libc::SYS_socket, libc::AF_UNIX)] {
        assert_eq!(decide(call, first), libc::SECCOMP_RET_ALLOW, "call {call} {first}");
    }
}

#[test]
fn a_stopped_home_leaves_the_system_thumbnailers_until_it_answers() {
    const INSIDE: &str = "REPRISE_THUMBNAILERS_HOME_TEST";
    if std::env::var_os(INSIDE).is_none() {
        crate::testfs::in_own_namespace(
            "thumbnailers::tests::a_stopped_home_leaves_the_system_thumbnailers_until_it_answers",
            INSIDE,
        );
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    // SAFETY: the child runs this one test, and no other thread reads the environment.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_DATA_HOME", home.join("data"));
        std::env::set_var("XDG_DATA_DIRS", t.path().join("system"));
    }
    let [mine, system] = &dirs()[..] else {
        panic!("a data home and a system data folder");
    };
    std::fs::create_dir_all(mine).unwrap();
    std::fs::create_dir_all(system).unwrap();
    let theirs = entry("/bin/sh %i %o", "image/x-system");
    std::fs::write(system.join("system.thumbnailer"), theirs).unwrap();
    let Some(stopped) = crate::testfs::StoppedMount::over(mine) else {
        return;
    };
    let list = crate::testfs::within(installed);
    assert!(list.for_mime("image/x-system").is_some(), "the system's thumbnailer");
    let read = home_read().expect("the read of home's folder is out");
    let (told, ended) = std::sync::mpsc::channel::<()>();
    read.on_end(told);
    assert!(
        crate::testfs::within(|| installed().for_mime("image/x-system").is_some()),
        "a second ask waits on nothing while the read is out"
    );
    drop(stopped);
    assert_eq!(
        ended.recv_timeout(Duration::from_secs(10)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected),
        "the host is told once the read ends"
    );
    assert!(read.ended());
    assert!(home_read().is_none());
    std::fs::write(mine.join("mine.thumbnailer"), entry("/bin/sh", "image/x-mine")).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while installed().for_mime("image/x-mine").is_none() {
        assert!(Instant::now() < until, "the user's thumbnailer once home answers");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn each(r: &Runner, argv: &[&Path], inputs: &[&str]) -> Vec<Option<Result<String, RunError>>> {
    let argv = argv.iter().map(|a| a.into()).collect();
    let inputs: Vec<&Path> = inputs.iter().map(Path::new).collect();
    r.stdout_each(argv, &inputs, &AtomicBool::new(false)).unwrap()
}

fn failed(answer: &Option<Result<String, RunError>>) -> bool {
    matches!(answer, Some(Err(RunError::Failed(_))))
}

#[test]
fn a_failing_or_flooding_run_answers_for_its_own_input_and_a_hanging_one_ends_the_batch() {
    let dir = tempfile::tempdir().unwrap();
    let p = script(
        dir.path(),
        "p.sh",
        "case \"$1\" in *fail*) echo partial; exit 3;; *flood*) exec yes;; *hang*) exec sleep 60;; esac\n\
         echo \"read $1\"",
    );
    let mut r = runner(dir.path(), PLENTY);
    r.short = Some(("hang", Duration::from_millis(500)));
    let started = Instant::now();
    let inputs = ["/m/a.ogg", "/m/fail", "/m/flood", "/m/it's b", "/m/hang", "/m/c"];
    let got = each(&r, &[&p], &inputs);
    assert_eq!(got[0], Some(Ok("read /m/a.ogg\n".into())));
    assert!(failed(&got[1]) && failed(&got[2]), "{got:?}");
    assert_eq!(got[3], Some(Ok("read /m/it's b\n".into())));
    assert_eq!(got[4..], [Some(Err(RunError::TimedOut)), None]);
    assert!(started.elapsed() < PLENTY);
}

#[test]
fn lanes_run_side_by_side_and_each_answer_stands_at_its_inputs_place() {
    let dir = tempfile::tempdir().unwrap();
    // The first waits for the third, which only another lane can reach.
    let p = script(
        dir.path(),
        "p.sh",
        &format!(
            "cd '{}'\ncase \"$1\" in 0) until [ -e go ]; do sleep 0.01; done;; 2) : >go;; esac\n\
             echo \"read $1\"",
            dir.path().display()
        ),
    );
    let mut r = runner(dir.path(), PLENTY);
    r.lanes = 3;
    let inputs = ["0", "1", "2", "3", "4", "5", "6"];
    let want: Vec<_> = (inputs.iter()).map(|i| Some(Ok(format!("read {i}\n")))).collect();
    assert_eq!(each(&r, &[&p], &inputs), want);
}

#[test]
fn a_run_that_hangs_leaves_the_ones_beside_it_and_after_it_unanswered() {
    let dir = tempfile::tempdir().unwrap();
    let p = script(
        dir.path(),
        "p.sh",
        // The hang starts once the first has answered and the slow one after it runs.
        &format!(
            "cd '{}'\ncase \"$1\" in b) until [ -e slow ]; do sleep 0.01; done;; \
             slow) : >slow; exec sleep 60;; hang) exec sleep 60;; esac; echo \"$1\"",
            dir.path().display()
        ),
    );
    let mut r = runner(dir.path(), PLENTY);
    r.lanes = 2;
    r.short = Some(("hang", Duration::from_millis(500)));
    let got = each(&r, &[&p], &["a", "b", "slow", "hang", "c", "d"]);
    let read = |i: &str| Some(Ok(format!("{i}\n")));
    let hung = Some(Err(RunError::TimedOut));
    assert_eq!(got, [read("a"), read("b"), None, hung, None, None]);
}

#[test]
fn a_batch_that_ends_by_itself_says_try_again_for_each_input_it_was_at_and_failed_for_one_alone() {
    let dir = tempfile::tempdir().unwrap();
    let p = script(
        dir.path(),
        "p.sh",
        &format!(
            "cd '{}'\ncase \"$1\" in end) until [ -e slow ]; do sleep 0.01; done; kill -s KILL 0;; \
             slow) : >slow; exec sleep 60;; esac; echo \"$1\"",
            dir.path().display()
        ),
    );
    let mut r = runner(dir.path(), PLENTY);
    r.lanes = 2;
    let got = each(&r, &[&p], &["a", "b", "slow", "end", "c", "d"]);
    let read = |i: &str| Some(Ok(format!("{i}\n")));
    let again = || Some(Err(RunError::TimedOut));
    assert_eq!(got, [read("a"), read("b"), again(), again(), None, None]);
    let got = each(&r, &[&p], &["end"]);
    assert!(failed(&got[0]) && got.len() == 1, "{got:?}");
}

#[test]
fn a_batchs_runs_are_started_by_their_lane_with_no_process_between() {
    let dir = tempfile::tempdir().unwrap();
    let p = script(dir.path(), "p.sh", "echo \"$PPID\"");
    let mut r = runner(dir.path(), PLENTY);
    r.lanes = 2;
    let got = each(&r, &[&p], &["a", "b", "c", "d"]);
    assert!(got.iter().all(|g| matches!(g, Some(Ok(_)))), "{got:?}");
    assert_eq!((&got[0], &got[1]), (&got[2], &got[3]));
    assert_ne!(got[0], got[1]);
}

#[test]
fn a_batch_hands_each_name_to_its_program_as_one_word_however_odd_or_long() {
    let dir = tempfile::tempdir().unwrap();
    let p = script(dir.path(), "p.sh", "printf 'read %s|' \"$@\"");
    let r = runner(dir.path(), PLENTY);
    let deep = format!("/{}", vec!["d".repeat(250); 48].join("/"));
    let mut inputs = vec!["/m/new\nline", "/m/$(touch made)", "/m/*", "-n"];
    inputs.extend(std::iter::repeat_n(deep.as_str(), 12));
    let got = each(&r, &[&p], &inputs);
    let want: Vec<_> = (inputs.iter()).map(|i| Some(Ok(format!("read {i}|")))).collect();
    assert_eq!(got, want);
    assert!(!dir.path().join("made").exists());
}

#[test]
fn a_run_that_writes_the_line_of_an_answer_cannot_answer_for_the_next_input() {
    let dir = tempfile::tempdir().unwrap();
    let p = script(
        dir.path(),
        "p.sh",
        "case \"$1\" in a) printf '0 0\\n1 0\\nforged';; *) echo \"read $1\";; esac",
    );
    let r = runner(dir.path(), PLENTY);
    let got = each(&r, &[&p], &["a", "b"]);
    assert_eq!(got, [Some(Ok("0 0\n1 0\nforged".into())), Some(Ok("read b\n".into()))]);
}

#[test]
fn a_stopped_batch_ends_at_once_with_the_answers_so_far() {
    let dir = tempfile::tempdir().unwrap();
    let hangs = dir.path().join("hangs");
    let p = script(
        dir.path(),
        "p.sh",
        &format!(
            "case \"$1\" in *hang*) touch '{}'; exec sleep 60;; esac; echo \"$1\"",
            hangs.display()
        ),
    );
    let r = runner(dir.path(), PLENTY);
    let stop = Arc::new(AtomicBool::new(false));
    let set = stop.clone();
    let started = Instant::now();
    std::thread::spawn(move || {
        while !hangs.exists() && started.elapsed() < PLENTY {
            std::thread::sleep(Duration::from_millis(20));
        }
        set.store(true, Ordering::Relaxed);
    });
    let inputs = ["a", "hang", "b"].map(Path::new);
    let got = r.stdout_each(vec![p.into()], &inputs, &stop).unwrap();
    assert_eq!(got, [Some(Ok("a\n".to_string())), None, None]);
    assert!(started.elapsed() < PLENTY);
}

#[test]
fn a_batch_starts_one_scope_described_by_its_program_after_one_test_of_the_jail_for_all() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("scopes");
    let mut jail = fake_jail(dir.path(), "unbindable");
    if let Jail::Bwrap { systemd_run, .. } = &mut jail {
        *systemd_run = script(
            dir.path(),
            "systemd-run",
            &format!(
                "while [ \"$1\" != -- ]; do [ \"$1\" = --description ] && echo \"$2\" >>'{}'; \
                 shift; done; shift; exec \"$@\"",
                log.display()
            ),
        );
    }
    let p = script(dir.path(), "p.sh", "echo \"$1\"");
    let r = Runner::new(dir.path(), PLENTY, jail.clone());
    let got = each(&r, &[&p], &["/m/a", "/m/unbindable", "/m/b"]);
    assert_eq!(got[0], Some(Ok("/m/a\n".into())));
    assert!(failed(&got[1]), "{got:?}");
    assert_eq!(got[2], Some(Ok("/m/b\n".into())));
    let second = Runner { starts: r.starts.clone(), ..Runner::new(dir.path(), PLENTY, jail) };
    each(&second, &[&p], &["/m/a"]);
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "Reprise thumbnailer true\nReprise thumbnailer p.sh\nReprise thumbnailer p.sh\n",
        "the jail check, then the batches"
    );
    if let (Some(a), Some(b)) = (Runner::jailed(), Runner::jailed()) {
        assert!(Arc::ptr_eq(&a.starts, &b.starts));
    }
}

/// Without the scope, as a test session has no user bus. None, reported, where bubblewrap does
/// not run.
pub(crate) fn bwrap_jail(dir: &Path) -> Option<Jail> {
    let bwrap = resolve("bwrap", std::env::var_os("PATH").as_deref()).filter(|bwrap| {
        Command::new(bwrap)
            .args(["--ro-bind", "/", "/", "--unshare-all", "true"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    });
    let Some(bwrap) = bwrap else {
        reprisebus::testbus::skipped("bubblewrap does not run here");
        return None;
    };
    let skip = "while [ \"$1\" != -- ]; do shift; done; shift; exec \"$@\"";
    Some(Jail::Bwrap { bwrap, systemd_run: script(dir, "systemd-run", skip) })
}

#[test]
fn each_jail_of_a_batch_sees_only_its_own_input_and_a_fresh_scratch_folder() {
    let dir = tempfile::tempdir().unwrap();
    let Some(jail) = bwrap_jail(dir.path()) else { return };
    let music = dir.path().join("music");
    std::fs::create_dir(&music).unwrap();
    let (a, b, key, notes) =
        (music.join("a.mp3"), music.join("b.mp3"), dir.path().join("key"), music.join("notes.mp3"));
    std::fs::write(&a, "A").unwrap();
    std::fs::write(&b, "B").unwrap();
    std::fs::write(&key, "K").unwrap();
    std::os::unix::fs::symlink(&key, &notes).unwrap();
    let p = script(
        dir.path(),
        "p.sh",
        &format!(
            "for f in '{a}' '{b}' '{key}' '{notes}'; do\n\
             [ \"$f\" != \"$1\" ] && [ -e \"$f\" ] && echo \"sees $f\"\n\
             done\n\
             [ -e '{dir}'/reprise-thumbnailer-* ] && echo 'sees the answers'\n\
             [ -e left ] && echo 'sees an earlier scratch'\n\
             grep -q '^Seccomp:.2$' /proc/self/status || echo 'has no filter'\n\
             touch left\n\
             cat \"$1\"",
            a = a.display(),
            b = b.display(),
            key = key.display(),
            notes = notes.display(),
            dir = dir.path().display(),
        ),
    );
    let r = Runner::new(dir.path(), PLENTY, jail);
    let inputs = [&a, &b, &notes].map(|p| p.to_str().unwrap());
    let got = each(&r, &[&p], &inputs);
    assert_eq!(got, ["A", "B", "K"].map(|o| Some(Ok(o.into()))));
}

#[test]
fn a_file_the_jail_cannot_bind_answers_for_itself_alone() {
    let dir = tempfile::tempdir().unwrap();
    let Some(jail) = bwrap_jail(dir.path()) else { return };
    let (a, looped, b) =
        (dir.path().join("a.mp3"), dir.path().join("loop.mp3"), dir.path().join("b.mp3"));
    std::fs::write(&a, "A").unwrap();
    std::fs::write(&b, "B").unwrap();
    std::os::unix::fs::symlink(&looped, &looped).unwrap();
    let p = script(dir.path(), "p.sh", "cat \"$1\"");
    let r = Runner::new(dir.path(), PLENTY, jail);
    let inputs = [&a, &looped, &b].map(|p| p.to_str().unwrap());
    let got = each(&r, &[&p], &inputs);
    assert_eq!(got[0], Some(Ok("A".into())));
    assert!(failed(&got[1]), "{got:?}");
    assert_eq!(got[2], Some(Ok("B".into())));
}

#[test]
fn the_jails_scope_caps_its_memory_and_is_described_by_its_program_alone() {
    let jail =
        Jail::Bwrap { bwrap: "/usr/bin/bwrap".into(), systemd_run: "/usr/bin/systemd-run".into() };
    let argv = jail
        .wrap(
            vec!["true".into(), "--some-long-argument".into()],
            &[],
            Path::new("/home/u/Music/a.mp3"),
            Path::new("/run/user/1000/reprise-thumb-1"),
            3,
        )
        .unwrap();
    let args: Vec<&str> = argv.iter().map(|a| a.to_str().unwrap()).collect();
    let at = args.iter().position(|a| *a == "--description").unwrap();
    assert_eq!(args[at + 1], "Reprise thumbnailer true");
    let own = args.iter().position(|a| *a == "--").unwrap();
    assert!(at < own, "{args:?}");
    assert!(args[..own].contains(&"MemoryMax=536870912"), "{args:?}");
}

#[test]
fn a_thumbnailer_in_its_scope_gets_its_arguments_as_written() {
    let jail = Jail::Bwrap { bwrap: "bwrap".into(), systemd_run: "systemd-run".into() };
    let name = "a ${HOME} $HOME $$ %h b.pdf";
    if let Some(got) = crate::testfs::printed_in_scope(&jail.scope("printf"), name) {
        assert_eq!(got, name);
    }
}

/// Its pid is past the kernel's highest, so no process has it.
fn dead_scratch(parent: &Path, n: u32) -> PathBuf {
    let dir = parent.join(format!("{SCRATCH_PREFIX}{}-{n}", u32::MAX - 1));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("batch.sh"), b"x").unwrap();
    dir
}

#[test]
fn only_an_exact_scratch_folder_name_has_a_pid() {
    assert_eq!(scratch_pid("reprise-thumbnailer-41-7"), Some(41));
    for other in [
        "reprise-thumbnailer-0.lock",
        "reprise-thumbnailer-41",
        "reprise-thumbnailer-41-",
        "reprise-thumbnailer--7",
        "reprise-thumbnailer-41-7.lock",
        "reprise-thumbnailer-41-7-1",
        "reprise-thumbnailer-+41-7",
        "reprise-thumbnailer-041-7",
        "reprise-thumbnailer-41-07",
        "reprise-thumbnailer-99999999999-7",
        "reprise-preview-41-7",
        "my-reprise-thumbnailer-41-7",
    ] {
        assert_eq!(scratch_pid(other), None, "{other}");
    }
}

#[test]
fn the_sweep_takes_only_folders_of_this_user_whose_process_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: String| dir.path().join(name);
    let dead = [dead_scratch(dir.path(), 0), dead_scratch(dir.path(), 1)];
    let live = [
        at(format!("{SCRATCH_PREFIX}{}-0", std::process::id())),
        at(format!("{SCRATCH_PREFIX}1-0")),
        at(format!("{SCRATCH_PREFIX}{}-0.old", u32::MAX - 1)),
    ];
    for d in &live {
        std::fs::create_dir(d).unwrap();
    }
    let file = at(format!("{SCRATCH_PREFIX}{}-9", u32::MAX - 1));
    std::fs::write(&file, b"x").unwrap();

    sweep(dir.path(), me() + 1, SWEEP_MAX);
    assert!(dead.iter().all(|d| d.join("batch.sh").exists()));

    sweep(dir.path(), me(), SWEEP_MAX);
    assert!(dead.iter().all(|d| !d.exists()));
    assert!(live.iter().all(|d| d.exists()) && file.exists());
}

#[test]
fn the_sweeps_limit_counts_the_folders_removed_and_not_the_ones_that_stay() {
    let dir = tempfile::tempdir().unwrap();
    // Links stay, and are made on both sides of the dead folders so that some are read first.
    let links = |from: u32| {
        for n in from..from + 20 {
            let name = format!("{SCRATCH_PREFIX}{}-{n}", u32::MAX - 1);
            std::os::unix::fs::symlink(dir.path(), dir.path().join(name)).unwrap();
        }
    };
    links(2);
    let dead = [dead_scratch(dir.path(), 0), dead_scratch(dir.path(), 1)];
    links(22);
    for left in [1, 0] {
        sweep(dir.path(), me(), 1);
        assert_eq!(dead.iter().filter(|d| d.exists()).count(), left);
    }
}

/// As a run may: 200 folders deep, with `a/b` and `dir` closed to their owner.
fn fill(dir: &Path) {
    let inner = dir.join("a/b");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(inner.join("f"), b"x").unwrap();
    std::fs::create_dir_all(dir.join(vec!["d"; 200].join("/"))).unwrap();
    for closed in [&inner, &dir.join("a"), dir] {
        std::fs::set_permissions(closed, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
}

#[test]
fn a_deep_folder_a_run_closed_to_its_owner_goes_in_the_sweep_and_at_the_runs_end() {
    let dir = tempfile::tempdir().unwrap();
    let dead = dead_scratch(dir.path(), 0);
    fill(&dead);
    sweep(dir.path(), me(), SWEEP_MAX);
    assert!(!dead.exists());

    let own = Scratch::new(dir.path()).unwrap();
    let path = own.0.clone();
    fill(&path);
    drop(own);
    assert!(!path.exists());
}

#[test]
fn a_file_a_run_leaves_while_its_folder_goes_is_removed_too() {
    let dir = tempfile::tempdir().unwrap();
    let own = Scratch::new(dir.path()).unwrap();
    let path = own.0.clone();
    let (late, once) = (path.join("late"), std::cell::Cell::new(true));
    crate::ops::LISTED.set(Some(Box::new(move |_| {
        if once.replace(false) {
            std::fs::write(&late, b"x").unwrap();
        }
    })));
    drop(own);
    crate::ops::LISTED.set(None);
    assert!(!path.exists());
}

#[test]
fn the_first_run_of_a_process_sweeps_and_a_later_one_does_not() {
    const INSIDE: &str = "REPRISE_THUMBNAILERS_SWEEP_TEST";
    if std::env::var_os(INSIDE).is_none() {
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "thumbnailers::tests::the_first_run_of_a_process_sweeps_and_a_later_one_does_not",
            ])
            .env(INSIDE, "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        return;
    }
    let [first, later] = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let [swept, stays] = [&first, &later].map(|d| dead_scratch(d.path(), 0));
    let _one = Scratch::new(first.path()).unwrap();
    let until = Instant::now() + PLENTY;
    while swept.exists() {
        assert!(Instant::now() < until, "the first run sweeps");
        std::thread::sleep(Duration::from_millis(20));
    }
    let _two = Scratch::new(later.path()).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(stays.exists());
}

#[test]
fn a_removal_never_follows_a_link_even_one_swapped_in_for_an_open_folder() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("keep"), b"x").unwrap();
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o750)).unwrap();
    let link = |at: &Path| std::os::unix::fs::symlink(&outside, at).unwrap();
    let untouched = || {
        let mode = std::fs::metadata(&outside).unwrap().permissions().mode();
        outside.join("keep").exists() && mode & 0o777 == 0o750
    };

    let named = dir.path().join(format!("{SCRATCH_PREFIX}{}-0", u32::MAX - 1));
    link(&named);
    let holds = dead_scratch(dir.path(), 1);
    link(&holds.join("inside"));
    sweep(dir.path(), me(), SWEEP_MAX);
    assert!(untouched() && named.is_symlink() && !holds.exists());

    // Swapped in once the removal has opened and listed the folder.
    let swapped = dead_scratch(dir.path(), 2);
    let moved = dir.path().join("moved");
    let (from, to, target) = (swapped.clone(), moved.clone(), outside.clone());
    crate::ops::LISTED.set(Some(Box::new(move |_| {
        if std::fs::rename(&from, &to).is_ok() {
            std::os::unix::fs::symlink(&target, &from).unwrap();
        }
    })));
    assert!(!remove(&swapped, me()));
    crate::ops::LISTED.set(None);
    assert!(untouched() && swapped.is_symlink());
    assert!(!moved.join("batch.sh").exists(), "the open folder is emptied");
}
