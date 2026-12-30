use super::*;
use crate::model::{NEVER, Run};
use reprisebus::testbus;
use zbus::fdo;

const S: u64 = 1_000_000;
const HOME: &str = "/home/u/.config/systemd/user";

#[derive(Clone, Default)]
struct Spec {
    load: &'static str,
    active: &'static str,
    file: &'static str,
    description: &'static str,
    /// None for a service.
    runs: Option<&'static str>,
    calendar: Vec<(String, String, u64)>,
    monotonic: Vec<(String, u64, u64)>,
    next_realtime: u64,
    next_monotonic: u64,
    last: u64,
    /// `LastTriggerUSecMonotonic`: 0 when `last` is only the date of the stamp file.
    last_monotonic: u64,
    /// A service's `ExecMainStartTimestamp` and a unit's `InactiveExitTimestamp`.
    main_start: u64,
    inactive_exit: u64,
    exec: Vec<ExecCommand>,
    result: &'static str,
    code: i32,
    status: i32,
    /// The unit's `FragmentPath`; empty for `HOME/<description>`.
    fragment: String,
    conditions: Vec<(String, bool, bool, String, i32)>,
    /// The id of the unit's queued job, 0 for none.
    job: u32,
    wanted_by: &'static [&'static str],
    /// What `GetUnitFileState` says, once a disable is through too.
    global: &'static str,
}

fn object(name: &str) -> String {
    let escaped: String = name
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => (b as char).to_string(),
            b => format!("_{b:02x}"),
        })
        .collect();
    format!("{UNITS}/{escaped}")
}

/// The calls the manager took, as `Method arg`.
type Calls = Arc<Mutex<Vec<String>>>;

struct Manager {
    units: Vec<(&'static str, Spec)>,
    /// Unit files with no loaded unit behind them.
    files: Vec<&'static str>,
    calls: Calls,
}

impl Manager {
    fn note(&self, call: String) {
        lock(&self.calls).push(call);
    }
}

fn path(name: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(object(name)).unwrap()
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.systemd1")]
enum ManagerError {
    NoSuchUnit(String),
}

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Manager {
    fn list_units_by_patterns(&self, _states: Vec<String>, patterns: Vec<String>) -> Vec<Listed> {
        assert_eq!(patterns, ["*.timer"]);
        let job = OwnedObjectPath::try_from("/").unwrap();
        (self.units.iter())
            .filter(|(n, s)| n.ends_with(".timer") && !s.load.is_empty())
            .map(|(n, s)| {
                let (n, load, active) = (n.to_string(), s.load.into(), s.active.into());
                (
                    n.clone(),
                    n.clone(),
                    load,
                    active,
                    "".into(),
                    "".into(),
                    path(&n),
                    0,
                    "".into(),
                    job.clone(),
                )
            })
            .collect()
    }

    fn list_unit_files_by_patterns(
        &self,
        _states: Vec<String>,
        _patterns: Vec<String>,
    ) -> Vec<(String, String)> {
        (self.files.iter()).map(|f| (format!("{HOME}/{f}"), "disabled".to_string())).collect()
    }

    fn load_unit(&self, name: String) -> fdo::Result<OwnedObjectPath> {
        Ok(path(&name))
    }

    #[zbus(property)]
    fn unit_path(&self) -> Vec<String> {
        vec![format!("{HOME}.control"), HOME.into(), "/etc/systemd/user".into()]
    }

    fn start_unit(&self, name: String, mode: String) -> fdo::Result<OwnedObjectPath> {
        if name == "refused.service" || name.contains("start-refused") {
            return Err(fdo::Error::AccessDenied("Interactive authentication required.".into()));
        }
        self.note(format!("StartUnit {name} {mode}"));
        Ok(path("job"))
    }

    /// Refuses the service of a timer in a real folder that is not there or runs nothing.
    fn stop_unit(&self, name: String, mode: String) -> Result<OwnedObjectPath, ManagerError> {
        self.note(format!("StopUnit {name} {mode}"));
        let timer = name.replace(".service", ".timer");
        let real = |s: &Spec| name != timer && !s.fragment.is_empty();
        let of = self.units.iter().find(|(n, s)| *n == timer && real(s));
        let service = of.map(|(_, s)| std::path::Path::new(&s.fragment).with_file_name(&name));
        let runs = |p| std::fs::read_to_string(p).is_ok_and(|t| t.contains("ExecStart="));
        match service.is_none_or(runs) {
            true => Ok(path("job")),
            false => Err(ManagerError::NoSuchUnit(format!("Unit {name} not loaded."))),
        }
    }

    fn enable_unit_files(
        &self,
        files: Vec<String>,
        runtime: bool,
        force: bool,
    ) -> fdo::Result<bool> {
        if files.iter().any(|f| f.contains("enable-refused")) {
            return Err(fdo::Error::FileNotFound("Unit file does not exist.".into()));
        }
        self.note(format!("EnableUnitFiles {} {runtime} {force}", files.join(",")));
        Ok(true)
    }

    fn disable_unit_files(
        &self,
        files: Vec<String>,
        runtime: bool,
    ) -> Vec<(String, String, String)> {
        self.note(format!("DisableUnitFiles {} {runtime}", files.join(",")));
        for (name, spec) in &self.units {
            let link = std::fs::read_link(&spec.fragment).is_ok();
            if link && files.iter().any(|f| f == name) {
                std::fs::remove_file(&spec.fragment).unwrap();
            }
        }
        Vec::new()
    }

    fn get_unit_file_state(&self, name: String) -> fdo::Result<String> {
        let unit = self.units.iter().find(|(n, _)| *n == name);
        match unit.map(|(_, spec)| spec.global) {
            Some("") => Ok("disabled".into()),
            Some(state) => Ok(state.into()),
            None => Err(fdo::Error::FileNotFound("Unit file does not exist.".into())),
        }
    }

    fn reload(&self) {
        self.note("Reload".into());
    }

    fn clean_unit(&self, name: String, mask: Vec<String>) {
        self.note(format!("CleanUnit {name} {}", mask.join(",")));
    }

    fn reset_failed_unit(&self, name: String) {
        self.note(format!("ResetFailedUnit {name}"));
    }
}

struct Unit(Spec);

#[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
impl Unit {
    #[zbus(property)]
    fn job(&self) -> (u32, OwnedObjectPath) {
        (self.0.job, path("job"))
    }
    #[zbus(property)]
    fn load_state(&self) -> String {
        self.0.load.into()
    }
    #[zbus(property)]
    fn active_state(&self) -> String {
        self.0.active.into()
    }
    #[zbus(property)]
    fn unit_file_state(&self) -> String {
        self.0.file.into()
    }
    #[zbus(property)]
    fn description(&self) -> String {
        self.0.description.into()
    }
    #[zbus(property)]
    fn inactive_exit_timestamp(&self) -> u64 {
        self.0.inactive_exit
    }
    #[zbus(property)]
    fn conditions(&self) -> Vec<(String, bool, bool, String, i32)> {
        self.0.conditions.clone()
    }
    #[zbus(property)]
    fn wanted_by(&self) -> Vec<String> {
        self.0.wanted_by.iter().map(|w| w.to_string()).collect()
    }
    #[zbus(property)]
    fn fragment_path(&self) -> String {
        match self.0.fragment.as_str() {
            "" => format!("{HOME}/{}", self.0.description),
            f => f.into(),
        }
    }
}

struct Timer(Spec);

#[zbus::interface(name = "org.freedesktop.systemd1.Timer")]
impl Timer {
    #[zbus(property)]
    fn unit(&self) -> String {
        self.0.runs.unwrap_or_default().into()
    }
    #[zbus(property)]
    fn timers_calendar(&self) -> Vec<(String, String, u64)> {
        self.0.calendar.clone()
    }
    #[zbus(property)]
    fn timers_monotonic(&self) -> Vec<(String, u64, u64)> {
        self.0.monotonic.clone()
    }
    #[zbus(property, name = "NextElapseUSecRealtime")]
    fn next_realtime(&self) -> u64 {
        self.0.next_realtime
    }
    #[zbus(property, name = "NextElapseUSecMonotonic")]
    fn next_monotonic(&self) -> u64 {
        self.0.next_monotonic
    }
    #[zbus(property, name = "LastTriggerUSec")]
    fn last(&self) -> u64 {
        self.0.last
    }
    #[zbus(property, name = "LastTriggerUSecMonotonic")]
    fn last_monotonic(&self) -> u64 {
        self.0.last_monotonic
    }
    #[zbus(property)]
    fn persistent(&self) -> bool {
        self.0.last != 0
    }
}

struct Service(Spec);

#[zbus::interface(name = "org.freedesktop.systemd1.Service")]
impl Service {
    #[zbus(property)]
    fn exec_start(&self) -> Vec<ExecCommand> {
        self.0.exec.clone()
    }
    #[zbus(property)]
    fn exec_main_start_timestamp(&self) -> u64 {
        self.0.main_start
    }
    #[zbus(property)]
    fn result(&self) -> String {
        self.0.result.into()
    }
    #[zbus(property)]
    fn exec_main_code(&self) -> i32 {
        self.0.code
    }
    #[zbus(property)]
    fn exec_main_status(&self) -> i32 {
        self.0.status
    }
}

fn exec(argv: &[&str]) -> ExecCommand {
    let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
    (argv[0].clone(), argv, false, 0, 0, 0, 0, 0, 0, 0)
}

fn units() -> Vec<(&'static str, Spec)> {
    let loaded = Spec { load: "loaded", ..Spec::default() };
    vec![
        (
            "backup.timer",
            Spec {
                active: "active",
                file: "enabled",
                description: "backup.timer",
                runs: Some("backup.service"),
                calendar: vec![("OnCalendar".into(), "*-*-* 03:00:00".into(), 0)],
                next_realtime: 2_000_000 * S,
                last: 1_900_000 * S,
                ..loaded.clone()
            },
        ),
        (
            "backup.service",
            Spec {
                active: "inactive",
                description: "Copy the photos",
                exec: vec![exec(&["/usr/bin/rsync", "-a", "/home/u/My Photos", "/mnt"])],
                main_start: 1_940_000 * S,
                inactive_exit: 1_940_000 * S,
                result: "exit-code",
                code: libc::CLD_EXITED,
                status: 23,
                ..loaded.clone()
            },
        ),
        ("gone.timer", Spec { load: "not-found", active: "inactive", ..Spec::default() }),
        (
            "off.timer",
            Spec {
                active: "inactive",
                file: "disabled",
                description: "off.timer",
                runs: Some("off.service"),
                monotonic: vec![("OnBootUSec".into(), 900 * S, 0)],
                next_realtime: NEVER,
                next_monotonic: NEVER,
                ..loaded.clone()
            },
        ),
        (
            "off.service",
            Spec {
                load: "not-found",
                active: "inactive",
                description: "off.service",
                ..Spec::default()
            },
        ),
    ]
}

async fn manager(bus: &testbus::Bus) -> (Connection, Connection, Calls) {
    manager_with(bus, Vec::new()).await
}

async fn manager_with(
    bus: &testbus::Bus,
    more: Vec<(&'static str, Spec)>,
) -> (Connection, Connection, Calls) {
    let fake = testbus::connect(&bus.1).await;
    let calls = Calls::default();
    let mut units = units();
    units.extend(more);
    for (name, spec) in &units {
        let at = object(name);
        testbus::serve(&fake, at.as_str(), Unit(spec.clone())).await;
        match spec.runs {
            Some(_) => testbus::serve(&fake, at.as_str(), Timer(spec.clone())).await,
            None if spec.load == "loaded" => {
                testbus::serve(&fake, at.as_str(), Service(spec.clone())).await
            }
            None => {}
        }
    }
    let m = Manager {
        units,
        files: vec!["off.timer", "backup.timer", "nightly@.timer"],
        calls: Arc::clone(&calls),
    };
    testbus::serve(&fake, PATH, m).await;
    fake.request_name(DEST).await.unwrap();
    (fake, testbus::connect(&bus.1).await, calls)
}

#[test]
fn the_timers_read_from_the_manager_loaded_and_unit_files_alike() {
    let bus = testbus::bus_with_no_services();
    zbus::block_on(async move {
        let (_fake, conn, _) = manager(&bus).await;
        let now = (1_950_000 * S, 100 * S);
        assert_eq!(unit_dir(&conn).await.map(|f| f.own), Some(HOME.into()));
        let (tasks, paths) = read(&conn, now, None).await.unwrap();
        let names: Vec<&str> = tasks.iter().map(|t| t.timer.as_str()).collect();
        assert_eq!(
            names,
            ["backup.timer", "off.timer"],
            "a missing timer and a template are left out"
        );
        let backup = &tasks[0];
        assert_eq!(backup.name(), "Copy the photos");
        assert_eq!(backup.service, "backup.service");
        assert_eq!(backup.timer_state, "active");
        assert_eq!(backup.file_state, "enabled");
        assert_eq!(backup.service_state, "inactive");
        assert_eq!(backup.calendar, [("OnCalendar".to_string(), "*-*-* 03:00:00".to_string())]);
        assert_eq!(backup.next, Some(2_000_000 * S));
        assert_eq!(backup.last, Some(1_940_000 * S), "Run Now after the timer last fired");
        assert_eq!(backup.command, "/usr/bin/rsync -a \"/home/u/My Photos\" /mnt");
        assert_eq!(backup.result_text(), "Exited with status 23");
        assert_eq!(backup.file, format!("{HOME}/backup.timer"));
        let off = &tasks[1];
        assert_eq!(off.name(), "off");
        assert_eq!(off.next, None);
        assert_eq!(off.last, None);
        assert_eq!(off.service_state, "", "its unit has no file");
        assert!(!off.can_run());
        assert_eq!(off.monotonic, [("OnBootUSec".to_string(), 900 * S)]);
        assert!(paths.contains(&object("backup.timer")));
        assert!(paths.contains(&object("backup.service")));
        assert!(!paths.contains(&object("gone.timer")));
    });
}

#[test]
fn run_now_starts_the_timers_unit() {
    let bus = testbus::bus_with_no_services();
    zbus::block_on(async move {
        let (_fake, conn, calls) = manager(&bus).await;
        run_now(&conn, "backup.service").await.unwrap();
        assert_eq!(*lock(&calls), ["StartUnit backup.service replace"]);
        let refused = run_now(&conn, "refused.service").await;
        assert_eq!(
            refused.as_ref().map_err(told),
            Err("Interactive authentication required.".to_string())
        );
    });
}

#[test]
fn a_timer_whose_start_is_queued_is_on() {
    let bus = testbus::bus_with_no_services();
    let cleans = Spec { load: "loaded", ..Spec::default() };
    let cleans = ("clean.service", cleans);
    zbus::block_on(async move {
        for (active, job, on) in
            [("inactive", 0, false), ("inactive", 7, true), ("active", 0, true)]
        {
            let late = Spec {
                load: "loaded",
                active,
                job,
                runs: Some("clean.service"),
                ..Spec::default()
            };
            let (_fake, conn, _) =
                manager_with(&bus, vec![("late.timer", late), cleans.clone()]).await;
            let (tasks, _) = read(&conn, (0, 0), None).await.unwrap();
            let t = tasks.iter().find(|t| t.timer == "late.timer").unwrap();
            assert_eq!(t.on(), on, "{active}, job {job}");
        }
    });
}

#[test]
fn a_stamp_is_no_run_of_a_task_new_task_made() {
    let bus = testbus::bus_with_no_services();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let task = NewTask { run_missed: true, ..new_task() };
    let timer = units::write(&own(&dir), &task, &[], None).unwrap();
    let service = Spec { load: "loaded", active: "inactive", ..Spec::default() };
    zbus::block_on(async move {
        for (last_monotonic, last) in [(0, None), (5 * S, Some(1_900_000 * S))] {
            let made = Spec {
                active: "active",
                runs: Some("reprise-task-back-up.service"),
                last: 1_900_000 * S,
                last_monotonic,
                fragment: dir.join(&timer).to_string_lossy().into_owned(),
                ..service.clone()
            };
            let more = vec![
                ("reprise-task-back-up.timer", made),
                ("reprise-task-back-up.service", service.clone()),
            ];
            let (_fake, conn, _) = manager_with(&bus, more).await;
            let (tasks, _) = read(&conn, (0, 0), Some(&dir)).await.unwrap();
            let t = tasks.iter().find(|t| t.timer == timer).unwrap();
            assert!(t.ours && t.run_missed);
            assert_eq!(t.last, last, "monotonic {last_monotonic}");
        }
    });
}

#[test]
fn enable_and_disable_change_the_unit_file_and_start_or_stop_the_timer() {
    let bus = testbus::bus_with_no_services();
    zbus::block_on(async move {
        let runtime = Spec { load: "loaded", ..Spec::default() };
        let (_fake, conn, calls) = manager_with(&bus, vec![("run.timer", runtime)]).await;
        let taken = || std::mem::take(&mut *lock(&calls));
        for file_state in ["disabled", "linked"] {
            enable(&conn, "off.timer", file_state, true).await.unwrap();
            assert_eq!(
                taken(),
                ["EnableUnitFiles off.timer false false", "Reload", "StartUnit off.timer replace"],
                "{file_state}"
            );
        }
        let returns = disable(&conn, None, "backup.timer", "enabled").await;
        assert!(!returns.unwrap(), "off until it is enabled");
        assert_eq!(
            taken(),
            ["DisableUnitFiles backup.timer false", "Reload", "StopUnit backup.timer replace"]
        );
        let returns = disable(&conn, None, "run.timer", "enabled-runtime").await;
        assert!(!returns.unwrap());
        assert_eq!(taken()[0], "DisableUnitFiles run.timer true");
        enable(&conn, "reprise-task-a.timer", "disabled", true).await.unwrap();
        assert_eq!(
            taken()[2..],
            ["CleanUnit reprise-task-a.timer state", "StartUnit reprise-task-a.timer replace"],
            "what passed while it was disabled was not missed"
        );
    });
}

#[test]
fn a_static_or_transient_timer_is_only_started_or_stopped() {
    let bus = testbus::bus_with_no_services();
    zbus::block_on(async move {
        let (_fake, conn, calls) = manager(&bus).await;
        enable(&conn, "tmp.timer", "static", true).await.unwrap();
        let returns = disable(&conn, None, "run-u5.timer", "transient").await;
        assert!(!returns.unwrap());
        assert_eq!(*lock(&calls), ["StartUnit tmp.timer replace", "StopUnit run-u5.timer replace"]);
    });
}

#[test]
fn disable_stops_a_timer_that_every_user_has_and_says_it_returns() {
    let bus = testbus::bus_with_no_services();
    zbus::block_on(async move {
        let loaded = Spec { load: "loaded", ..Spec::default() };
        let global = Spec { global: "enabled", ..loaded.clone() };
        let package = Spec { wanted_by: &["timers.target"], ..loaded.clone() };
        let units =
            vec![("global.timer", global), ("package.timer", package), ("lone.timer", loaded)];
        let (_fake, conn, calls) = manager_with(&bus, units).await;
        for (timer, file_state, returns) in [
            ("global.timer", "enabled", true),
            ("package.timer", "static", true),
            ("lone.timer", "static", false),
        ] {
            let done = disable(&conn, None, timer, file_state).await;
            assert_eq!(done.map_err(|e| told(&e)), Ok(returns), "{timer}");
            let stopped = lock(&calls).pop();
            assert_eq!(stopped, Some(format!("StopUnit {timer} replace")));
        }
    });
}

#[test]
fn disable_keeps_a_timers_file_that_is_a_link_and_drops_a_second_name() {
    let bus = testbus::bus_with_no_services();
    let tmp = tempfile::tempdir().unwrap();
    let (dir, dotfiles) = (tmp.path().join("units"), tmp.path().join("dotfiles"));
    for d in [&dir, &dotfiles] {
        std::fs::create_dir(d).unwrap();
        std::fs::write(d.join("backup-nightly.timer"), "").unwrap();
    }
    let link = |name: &str, to: &str| {
        let file = dir.join(name);
        std::os::unix::fs::symlink(to, &file).unwrap();
        Spec { load: "loaded", fragment: file.to_string_lossy().into_owned(), ..Spec::default() }
    };
    let target = "../dotfiles/backup-nightly.timer";
    let units = vec![
        ("nightly.timer", link("nightly.timer", target)),
        ("second.timer", link("second.timer", "backup-nightly.timer")),
    ];
    zbus::block_on(async move {
        let (_fake, conn, _calls) = manager_with(&bus, units).await;
        let folders = own(&dir);
        for (timer, left) in [("nightly.timer", Some(target)), ("second.timer", None)] {
            let done = disable(&conn, Some(&folders), timer, "enabled").await;
            assert_eq!(done.map_err(|e| told(&e)), Ok(false), "{timer}");
            let link = std::fs::read_link(dir.join(timer)).ok();
            assert_eq!(link.as_deref(), left.map(Path::new), "{timer}");
        }
    });
}

fn signal(
    path: &str,
    iface: &str,
    member: &str,
    body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
) -> Message {
    Message::signal(path, iface, member).build(body).unwrap()
}

#[test]
fn a_read_follows_timers_shown_units_unit_files_and_finished_reloads() {
    let shown = HashSet::from([object("backup.service")]);
    let changed = |path: &str, iface: &str| {
        let body = (iface, Props::new(), Vec::<String>::new());
        relevant(&signal(path, PROPERTIES, "PropertiesChanged", &body), &shown)
    };
    assert!(changed(&object("any.timer"), TIMER));
    assert!(changed(&object("backup.service"), UNIT));
    assert!(!changed(&object("other.service"), UNIT), "a unit no timer shown runs");
    assert!(relevant(&signal(PATH, MANAGER, "UnitFilesChanged", &()), &shown));
    assert!(relevant(&signal(PATH, MANAGER, "Reloading", &false), &shown));
    assert!(!relevant(&signal(PATH, MANAGER, "Reloading", &true), &shown), "a reload starting");
}

fn own(dir: &Path) -> units::Folders {
    units::Folders { own: dir.into(), search: Vec::new(), runs: Some(dir.join("runs")) }
}

fn new_task() -> NewTask {
    NewTask {
        name: "Back up".into(),
        program: "/bin/true".into(),
        args: Vec::new(),
        schedule: units::Schedule::Daily { at: (3, 0) },
        run_missed: false,
    }
}

#[test]
fn new_task_writes_reloads_and_enables_its_timer() {
    let bus = testbus::bus_with_no_services();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    zbus::block_on(async move {
        let (_fake, conn, calls) = manager(&bus).await;
        let taken = ["reprise-task-back-up.timer".to_string()];
        let runs = own(&dir).runs.unwrap();
        let service = "reprise-task-back-up-2.service";
        crate::runs::keep(&runs, service, &Run::default()).unwrap();
        let timer = create(&conn, Some(&own(&dir)), &new_task(), &taken).await.unwrap();
        assert_eq!(left(&runs), [""; 0], "a task gone by hand left its last run");
        assert_eq!(timer, "reprise-task-back-up-2.timer");
        assert!(dir.join("reprise-task-back-up-2.service").is_file());
        assert_eq!(
            *lock(&calls),
            [
                "EnableUnitFiles reprise-task-back-up-2.timer false false",
                "Reload",
                "StartUnit reprise-task-back-up-2.timer replace",
            ]
        );
        lock(&calls).clear();
        let task = NewTask { name: "Late".into(), run_missed: true, ..new_task() };
        create(&conn, Some(&own(&dir)), &task, &[]).await.unwrap();
        assert_eq!(
            lock(&calls)[2..],
            [
                "CleanUnit reprise-task-late.timer state",
                "StartUnit reprise-task-late.timer replace",
            ],
            "a deleted task's stamp has it miss nothing"
        );
        lock(&calls).clear();
        let schedule = units::Schedule::AtLogOn;
        let task = NewTask { name: "Log on".into(), schedule, ..new_task() };
        create(&conn, Some(&own(&dir)), &task, &[]).await.unwrap();
        assert_eq!(
            *lock(&calls),
            ["EnableUnitFiles reprise-task-log-on.timer false false", "Reload"],
            "not run before the next log on"
        );
        let none = create(&conn, None, &new_task(), &[]).await;
        assert_eq!(none.map_err(|e| told(&e)), Err(tr!("no-unit-folder")));
    });
}

#[test]
fn a_name_another_task_has_by_now_is_refused_before_anything_is_written() {
    let bus = testbus::bus_with_no_services();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let timer = units::write(&own(&dir), &new_task(), &[], None).unwrap();
    let files = left(&dir);
    let made = Spec {
        load: "loaded",
        runs: Some("reprise-task-back-up.service"),
        fragment: dir.join(&timer).to_string_lossy().into_owned(),
        ..Spec::default()
    };
    let service = Spec { load: "loaded", description: "Back up", ..Spec::default() };
    let other = Spec { load: "loaded", runs: Some("clean.service"), ..Spec::default() };
    let cleans = Spec { load: "loaded", description: "Clean", ..Spec::default() };
    let units = vec![
        ("reprise-task-back-up.timer", made),
        ("reprise-task-back-up.service", service),
        ("clean.timer", other),
        ("clean.service", cleans),
    ];
    let named = |name: &str| NewTask { name: name.into(), ..new_task() };
    zbus::block_on(async move {
        let (_fake, conn, calls) = manager_with(&bus, units).await;
        let taken = Err("Another task already has this name.".to_string());
        let made = create(&conn, Some(&own(&dir)), &named("back  up."), &[]).await;
        assert_eq!(made.map_err(|e| told(&e)), taken);
        let was = new_task();
        let edited = edit(&conn, Some(&own(&dir)), &timer, &was, &named("clean")).await;
        assert_eq!(edited.map(|_| String::new()).map_err(|e| told(&e)), taken);
        assert_eq!(left(&dir), files);
        assert_eq!(*lock(&calls), [""; 0]);
        edit(&conn, Some(&own(&dir)), &timer, &was, &named("Back Up"))
            .await
            .expect("its own name in another case");
    });
}

fn left(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = walk(dir).chain(walk(&dir.join("timers.target.wants"))).collect();
    v.sort();
    v
}

fn walk(dir: &Path) -> impl Iterator<Item = String> {
    let read = std::fs::read_dir(dir).into_iter().flatten();
    read.map(|e| e.unwrap().file_name().into_string().unwrap())
}

#[test]
fn a_create_the_manager_refuses_after_writing_leaves_nothing() {
    let bus = testbus::bus_with_no_services();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    zbus::block_on(async move {
        let (_fake, conn, calls) = manager(&bus).await;
        let task = |name: &str| NewTask { name: name.into(), ..new_task() };
        let refused = create(&conn, Some(&own(&dir)), &task("enable refused"), &[]).await;
        assert_eq!(refused.map_err(|e| told(&e)), Err("Unit file does not exist.".into()));
        assert_eq!(left(&dir), Vec::<String>::new());
        let stale = "reprise-task-start-refused.timer";
        let wants = dir.join("timers.target.wants");
        std::fs::create_dir(&wants).unwrap();
        std::os::unix::fs::symlink(dir.join(stale), wants.join(stale)).unwrap();
        let refused = create(&conn, Some(&own(&dir)), &task("start refused"), &[]).await;
        assert_eq!(
            refused.map_err(|e| told(&e)),
            Err("Interactive authentication required.".into())
        );
        assert_eq!(
            left(&dir),
            [stale, "timers.target.wants"],
            "the files are gone, and the link the Create did not make stays"
        );
        let timer = "reprise-task-start-refused-2.timer";
        assert_eq!(
            *lock(&calls),
            [
                "DisableUnitFiles reprise-task-enable-refused.timer false",
                "Reload",
                &format!("EnableUnitFiles {timer} false false"),
                "Reload",
                &format!("DisableUnitFiles {timer} false"),
                "Reload",
            ]
        );
    });
}

#[test]
fn delete_removes_only_a_pair_new_task_wrote() {
    let bus = testbus::bus_with_no_services();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let folders = own(&dir);
    let timer = units::write(&folders, &new_task(), &[], None).unwrap();
    assert_eq!(timer, "reprise-task-back-up.timer");
    let made = Spec {
        load: "loaded",
        runs: Some("other.service"),
        fragment: dir.join(&timer).to_string_lossy().into_owned(),
        ..Spec::default()
    };
    let theirs = dir.join("backup.timer");
    std::fs::write(&theirs, format!("{}\n", units::MARKER)).unwrap();
    std::fs::write(dir.join("backup.service"), format!("{}\n", units::MARKER)).unwrap();
    zbus::block_on(async move {
        let (_fake, conn, calls) =
            manager_with(&bus, vec![("reprise-task-back-up.timer", made)]).await;
        let refused = delete(&conn, Some(&folders), "backup.timer").await;
        assert_eq!(refused.map_err(|e| told(&e)), Err(tr!("not-ours")));
        assert!(theirs.exists() && lock(&calls).is_empty());
        let service = timer.replace(".timer", ".service");
        let runs = folders.runs.clone().unwrap();
        crate::runs::keep(&runs, &service, &Run::default()).unwrap();
        delete(&conn, Some(&folders), &timer).await.unwrap();
        assert_eq!(left(&runs), [""; 0]);
        std::fs::remove_dir(&runs).unwrap();
        assert_eq!(
            *lock(&calls),
            [
                format!("DisableUnitFiles {timer} false"),
                format!("StopUnit {timer} replace"),
                format!("StopUnit {service} replace"),
                format!("CleanUnit {timer} state"),
                "Reload".to_string(),
                format!("ResetFailedUnit {service}"),
            ]
        );
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["backup.service", "backup.timer"],
            "the service named by the unit, not the timer's Unit="
        );
        let whole = units::texts(&new_task(), None).unwrap().0;
        let cut = whole.split("ExecStart").next().unwrap();
        // Gone is a half-done Delete, the others are damaged.
        for now in [None, Some(""), Some("\0\0\0"), Some(cut)] {
            units::write(&folders, &new_task(), &[], None).unwrap();
            std::fs::remove_file(dir.join(&service)).unwrap();
            if let Some(text) = now {
                std::fs::write(dir.join(&service), text).unwrap();
            }
            delete(&conn, Some(&folders), &timer).await.unwrap();
            assert!(!dir.join(&timer).exists() && !dir.join(&service).exists(), "{now:?}");
        }
    });
}

#[test]
fn edit_rewrites_only_a_pair_new_task_wrote_unchanged_since_and_reloads() {
    let bus = testbus::bus_with_no_services();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let timer = units::write(&own(&dir), &new_task(), &[], None).unwrap();
    let made = Spec {
        load: "loaded",
        runs: Some("reprise-task-back-up.service"),
        fragment: dir.join(&timer).to_string_lossy().into_owned(),
        ..Spec::default()
    };
    let theirs = dir.join("backup.timer");
    std::fs::write(&theirs, format!("{}\n", units::MARKER)).unwrap();
    std::fs::write(dir.join("backup.service"), format!("{}\n", units::MARKER)).unwrap();
    let changed =
        NewTask { name: "Back up hourly".into(), schedule: units::Schedule::Hourly, ..new_task() };
    zbus::block_on(async move {
        let service = Spec { load: "loaded", ..Spec::default() };
        let units =
            vec![("reprise-task-back-up.timer", made), ("reprise-task-back-up.service", service)];
        let (_fake, conn, calls) = manager_with(&bus, units).await;
        let was = new_task();
        let refused = edit(&conn, Some(&own(&dir)), "backup.timer", &was, &changed).await;
        assert_eq!(refused.map_err(|e| told(&e)), Err(tr!("not-ours")));
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), format!("{}\n", units::MARKER));
        let path = dir.join(&timer).with_extension("service");
        let opened = std::fs::read_to_string(&path).unwrap();
        let by_hand = opened.clone() + "Environment=A=1\n";
        std::fs::write(&path, &by_hand).unwrap();
        let refused = edit(&conn, Some(&own(&dir)), &timer, &was, &changed).await;
        assert_eq!(refused.map_err(|e| told(&e)), Err(tr!("edit-changed")));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            by_hand,
            "a change made while the box was open stays"
        );
        std::fs::write(&path, &opened).unwrap();
        edit(&conn, Some(&own(&dir)), &timer, &was, &changed).await.unwrap();
        assert_eq!(units::read(&dir, &timer), Some(changed));
        assert_eq!(*lock(&calls), ["Reload"]);
    });
}

#[test]
fn an_edit_away_from_once_per_startup_drops_the_tasks_stamps() {
    let bus = testbus::bus_with_no_services();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("units");
    let stamps = tmp.path().join("state/reprise/schedtasks");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(&stamps).unwrap();
    let at_startup = NewTask { schedule: units::Schedule::AtStartup, ..new_task() };
    let notifier = Path::new("/usr/bin/reprise-schedtasks");
    let timer = units::write(&own(&dir), &at_startup, &[], Some(notifier)).unwrap();
    let boot = "20956c8391bb4f9da73ecc05a087448b";
    let stamp = format!("reprise-task-back-up.{boot}");
    let other = format!("reprise-task-back-up-2.{boot}");
    for name in [&stamp, &other] {
        std::fs::write(stamps.join(name), "").unwrap();
    }
    let made = Spec {
        load: "loaded",
        runs: Some("reprise-task-back-up.service"),
        fragment: dir.join(&timer).to_string_lossy().into_owned(),
        ..Spec::default()
    };
    let service = Spec {
        load: "loaded",
        active: "inactive",
        conditions: vec![(
            "ConditionPathExists".into(),
            false,
            true,
            stamps.join(&stamp).to_string_lossy().into_owned(),
            0,
        )],
        ..Spec::default()
    };
    let units =
        vec![("reprise-task-back-up.timer", made), ("reprise-task-back-up.service", service)];
    let left = |d: &Path| {
        let mut v: Vec<String> = (std::fs::read_dir(d).unwrap())
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        v.sort();
        v
    };
    zbus::block_on(async move {
        let (_fake, conn, _calls) = manager_with(&bus, units).await;
        let daily = new_task();
        let was = units::read(&dir, &timer).unwrap();
        assert_eq!(was, at_startup);
        let unwritable = NewTask { args: vec!["\n".into()], ..new_task() };
        assert!(edit(&conn, Some(&own(&dir)), &timer, &was, &unwritable).await.is_err());
        assert_eq!(left(&stamps).len(), 2, "a refused edit leaves it run since startup");
        edit(&conn, Some(&own(&dir)), &timer, &was, &daily).await.unwrap();
        assert_eq!(left(&stamps), std::slice::from_ref(&other));
        std::fs::write(stamps.join(&stamp), "").unwrap();
        let hourly = NewTask { schedule: units::Schedule::Hourly, ..new_task() };
        edit(&conn, Some(&own(&dir)), &timer, &daily, &hourly).await.unwrap();
        assert_eq!(left(&stamps), [other, stamp]);
    });
}

const TIMER_NAME: &str = "reprise-task-back-up.timer";
const SERVICE_NAME: &str = "reprise-task-back-up.service";

/// What cuts an edit short. Its calls count from 1 ([`STEPS`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cut {
    None,
    /// The window dies once the manager carried out so many calls.
    Dies(usize),
    /// It dies when so many of the two files have their new name.
    Renamed(usize),
    /// The manager refuses this call alone.
    Refused(usize),
    /// It refuses that call and every later one.
    Gone(usize),
    /// Another link than ours wants the timer, so the manager never unloads it.
    Wanted,
    /// The new files cannot be written.
    Unwritable,
}

/// The `TimersMonotonic` name of a log-on timer's line; both kinds run within a start at once.
fn log_on_base(line: &str) -> Option<&'static str> {
    match line.split_once('=')?.0 {
        "OnActiveSec" => Some("OnActiveUSec"),
        "OnStartupSec" => Some("OnStartupUSec"),
        _ => None,
    }
}

/// One timer as a manager holds it, by systemd's rules for what a reload and a start run.
struct Held {
    dir: PathBuf,
    /// The link that enables it is on the disk, and as of the last reload something wants it.
    linked: bool,
    wanted: bool,
    /// The `On...=` line and the service's `ExecStart=` in force.
    line: String,
    command: String,
    active: bool,
    elapsed: bool,
    /// When it last started in µs; 0 once unloaded.
    since: u64,
    clock: u64,
    /// The next start counts from an earlier one, so it finds times missed.
    old: bool,
    /// `Persistent=` as loaded, and whether its stamp file, when there is one, is from an earlier
    /// start or run.
    persistent: bool,
    stamp: Option<bool>,
    /// The desktop is not up, so a start of a timer that makes up missed runs is only queued.
    log_on: bool,
    queued: bool,
    runs: u32,
    cut: Cut,
    calls: Vec<&'static str>,
    died: async_channel::Sender<()>,
}

impl Held {
    fn load(&mut self) {
        let read = |name: &str| std::fs::read_to_string(self.dir.join(name)).unwrap();
        let (timer, service) = (read(TIMER_NAME), read(SERVICE_NAME));
        let line = |text: &str, key: &str| {
            text.lines().find(|l| l.starts_with(key)).unwrap_or_default().to_string()
        };
        self.persistent = timer.contains("\nPersistent=true\n");
        (self.line, self.command) = (line(&timer, "On"), line(&service, "ExecStart="));
    }

    /// Works out the next run: a log-on schedule and a missed time run at once.
    fn wait(&mut self) {
        let log_on = log_on_base(&self.line).is_some();
        let past = self.line.contains("=2020");
        self.elapsed = log_on || past;
        if !past && (log_on || self.old) {
            self.runs += 1;
        }
    }

    fn desktop_is_up(&mut self) {
        self.log_on = false;
        if std::mem::take(&mut self.queued) {
            self.take("StartUnit");
        }
    }

    /// A new manager starts what is enabled.
    fn next_log_on(&mut self) {
        (self.active, self.queued, self.runs) = (false, false, 0);
        (self.since, self.old) = (0, false);
        self.take("Reload");
        if self.linked {
            self.take("StartUnit");
        }
    }

    fn take(&mut self, call: &str) {
        match call {
            "EnableUnitFiles" => self.linked = true,
            "DisableUnitFiles" => self.linked = false,
            "StopUnit" => (self.active, self.queued) = (false, false),
            "CleanUnit" if self.persistent && !self.active && !self.queued => self.stamp = None,
            "StartUnit" if self.persistent && self.log_on => self.queued = true,
            "StartUnit" if !self.active => {
                self.active = true;
                if self.persistent {
                    self.old |= self.stamp == Some(true);
                    self.stamp = Some(false);
                }
                self.wait();
                self.clock += 1;
                self.since = self.clock;
                self.old = false;
            }
            "Reload" => {
                self.wanted = self.linked || self.cut == Cut::Wanted;
                let line = self.line.clone();
                self.load();
                if self.active && !self.elapsed && line != self.line {
                    self.wait();
                }
            }
            _ => {}
        }
        // Stopped and wanted by nothing it is unloaded, and the next question reads its files.
        if !self.wanted && !self.active && !self.queued {
            (self.since, self.old) = (0, false);
            self.load();
        }
    }
}

type Shared = Arc<Mutex<Held>>;

struct HeldManager(Shared);

impl HeldManager {
    async fn called(&self, call: &'static str) -> fdo::Result<OwnedObjectPath> {
        let died = {
            let mut held = lock(&self.0);
            held.calls.push(call);
            let n = held.calls.len();
            match held.cut {
                Cut::Refused(at) if n == at => {
                    return Err(fdo::Error::Failed("Access denied".into()));
                }
                Cut::Gone(at) if n >= at => {
                    return Err(fdo::Error::Failed("Access denied".into()));
                }
                Cut::Dies(done) if n > done => Some(held.died.clone()),
                Cut::Renamed(_) if call == "EnableUnitFiles" => Some(held.died.clone()),
                _ => {
                    held.take(call);
                    None
                }
            }
        };
        if let Some(died) = died {
            died.send(()).await.unwrap();
            std::future::pending::<()>().await;
        }
        Ok(path("job"))
    }
}

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl HeldManager {
    fn load_unit(&self, name: String) -> OwnedObjectPath {
        path(&name)
    }
    async fn reload(&self) -> fdo::Result<()> {
        self.called("Reload").await.map(drop)
    }
    async fn stop_unit(&self, _name: String, _mode: String) -> fdo::Result<OwnedObjectPath> {
        self.called("StopUnit").await
    }
    async fn start_unit(&self, _name: String, _mode: String) -> fdo::Result<OwnedObjectPath> {
        self.called("StartUnit").await
    }
    async fn enable_unit_files(
        &self,
        _files: Vec<String>,
        _runtime: bool,
        _force: bool,
    ) -> fdo::Result<bool> {
        self.called("EnableUnitFiles").await.map(|_| true)
    }
    async fn disable_unit_files(&self, _files: Vec<String>, _runtime: bool) -> fdo::Result<bool> {
        self.called("DisableUnitFiles").await.map(|_| true)
    }
    async fn get_unit_file_state(&self, _name: String) -> fdo::Result<String> {
        self.called("GetUnitFileState").await?;
        Ok(if lock(&self.0).wanted { "enabled" } else { "disabled" }.into())
    }
    async fn clean_unit(&self, _name: String, mask: Vec<String>) -> fdo::Result<()> {
        assert_eq!(mask, ["state"]);
        self.called("CleanUnit").await.map(drop)
    }
}

struct HeldUnit(Shared);

#[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
impl HeldUnit {
    #[zbus(property)]
    fn load_state(&self) -> &str {
        "loaded"
    }
    #[zbus(property)]
    fn active_state(&self) -> &str {
        if lock(&self.0).active { "active" } else { "inactive" }
    }
    #[zbus(property)]
    fn unit_file_state(&self) -> &str {
        if lock(&self.0).linked { "enabled" } else { "disabled" }
    }
    #[zbus(property)]
    fn job(&self) -> (u32, OwnedObjectPath) {
        (lock(&self.0).queued as u32, path("job"))
    }
    #[zbus(property)]
    fn inactive_exit_timestamp(&self) -> u64 {
        lock(&self.0).since
    }
    #[zbus(property)]
    fn fragment_path(&self) -> String {
        lock(&self.0).dir.join(TIMER_NAME).to_string_lossy().into()
    }
}

struct HeldTimer(Shared);

#[zbus::interface(name = "org.freedesktop.systemd1.Timer")]
impl HeldTimer {
    #[zbus(property)]
    fn unit(&self) -> &str {
        SERVICE_NAME
    }
    #[zbus(property)]
    fn timers_calendar(&self) -> Vec<(String, String, u64)> {
        let held = lock(&self.0);
        let spec = held.line.strip_prefix("OnCalendar=");
        spec.map(|s| ("OnCalendar".into(), s.into(), 0)).into_iter().collect()
    }
    #[zbus(property)]
    fn timers_monotonic(&self) -> Vec<(String, u64, u64)> {
        let base = log_on_base(&lock(&self.0).line);
        base.map(|base| (base.into(), units::LOGON_DELAY_S * S, 0)).into_iter().collect()
    }
}

/// A task's schedule and whether it makes up missed runs.
type Timing = (units::Schedule, bool);

struct Trial {
    held: Shared,
    was: NewTask,
    dir: PathBuf,
    conn: Connection,
    died: async_channel::Receiver<()>,
    _fake: Connection,
    _tmp: tempfile::TempDir,
}

impl Trial {
    /// A task that is on, whose manager started its timer some runs ago.
    async fn new(bus: &testbus::Bus, was: Timing, cut: Cut) -> Trial {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let was = NewTask { schedule: was.0, run_missed: was.1, ..new_task() };
        units::write(&own(&dir), &was, &[], None).unwrap();
        let (tx, died) = async_channel::unbounded();
        let line = was.schedule.setting();
        let mut held = Held {
            dir: dir.clone(),
            linked: true,
            wanted: true,
            elapsed: log_on_base(&line).is_some() || line.contains("=2020"),
            line,
            command: String::new(),
            active: true,
            since: 1,
            clock: 1,
            old: true,
            persistent: was.run_missed,
            stamp: was.run_missed.then_some(true),
            log_on: false,
            queued: false,
            runs: 0,
            cut,
            calls: Vec::new(),
            died: tx,
        };
        held.load();
        let held = Arc::new(Mutex::new(held));
        let fake = testbus::connect(&bus.1).await;
        testbus::serve(&fake, object(TIMER_NAME).as_str(), HeldUnit(held.clone())).await;
        testbus::serve(&fake, object(TIMER_NAME).as_str(), HeldTimer(held.clone())).await;
        let service = Spec { load: "loaded", description: "Back up", ..Spec::default() };
        testbus::serve(&fake, object(SERVICE_NAME).as_str(), Unit(service)).await;
        testbus::serve(&fake, PATH, HeldManager(held.clone())).await;
        fake.request_name(DEST).await.unwrap();
        let conn = testbus::connect(&bus.1).await;
        Trial { held, was, dir, conn, died, _fake: fake, _tmp: tmp }
    }

    /// The new task has other arguments too, so a pair of two halves shows.
    fn edited(&self, (schedule, run_missed): Timing) -> NewTask {
        NewTask { schedule, run_missed, args: vec!["--new".into()], ..self.was.clone() }
    }

    /// None when the window died in the edit.
    async fn edit(&self, to: Timing) -> Option<Result<Edited, String>> {
        let folders = own(&self.dir);
        let files = [SERVICE_NAME, TIMER_NAME].map(|n| self.dir.join(n));
        let old = files.clone().map(|f| std::fs::read_to_string(f).unwrap());
        let mut task = self.edited(to);
        let cut = lock(&self.held).cut;
        if cut == Cut::Unwritable {
            task.args = vec!["\n".into()];
        }
        let done = {
            let edit = edit(&self.conn, Some(&folders), TIMER_NAME, &self.was, &task);
            let died = std::pin::pin!(self.died.recv());
            match futures_util::future::select(std::pin::pin!(edit), died).await {
                futures_util::future::Either::Left((done, _)) => Some(done.map_err(|e| told(&e))),
                futures_util::future::Either::Right(_) => None,
            }
        };
        if let Cut::Renamed(n) = cut {
            for (file, old) in files.iter().zip(&old).skip(n) {
                std::fs::write(file, old).unwrap();
            }
            lock(&self.held).load();
        }
        lock(&self.held).cut = if cut == Cut::Wanted { cut } else { Cut::None };
        done
    }

    /// What the window reads.
    async fn shown(&self) -> Task {
        task(&self.conn, TIMER_NAME, (0, 0), Some(&self.dir)).await.unwrap().unwrap().0
    }

    /// The task that the window shows as on, None for one that is off; never one of two halves.
    async fn on_with(&self, to: Timing, what: &str) -> Option<&'static str> {
        if !self.shown().await.on() {
            return None;
        }
        let pair = |t: &NewTask| {
            let exec = units::exec_start(&t.program, &t.args).unwrap();
            (t.schedule.setting(), format!("ExecStart={exec}"))
        };
        let held = lock(&self.held);
        let loaded = (held.line.clone(), held.command.clone());
        if loaded == pair(&self.was) {
            return Some("old");
        }
        assert_eq!(loaded, pair(&self.edited(to)), "{what}");
        Some("new")
    }
}

fn changes_of_timing() -> [(Timing, Timing); 12] {
    use units::Schedule;
    let once = |date| Schedule::Once { date, at: (9, 0) };
    let daily = new_task().schedule;
    [
        ((daily, false), (Schedule::Hourly, false)),
        ((daily, false), (once((2030, 1, 30)), false)),
        ((daily, false), (Schedule::AtLogOn, false)),
        ((Schedule::AtLogOn, false), (daily, false)),
        ((once((2020, 1, 30)), false), (daily, false)),
        ((daily, false), (daily, true)),
        ((daily, true), (daily, false)),
        ((daily, true), (Schedule::Hourly, true)),
        ((daily, true), (Schedule::AtLogOn, false)),
        ((daily, true), (once((2030, 1, 30)), true)),
        ((once((2030, 1, 30)), false), (once((2030, 1, 30)), true)),
        ((once((2020, 1, 30)), true), (once((2030, 1, 30)), true)),
    ]
}

/// The calls of an edit to the schedule of a task that is on. The files change before the sixth;
/// one that waits for the next log on ends with the seventh.
const STEPS: [&str; 9] = [
    "DisableUnitFiles",
    "Reload",
    "GetUnitFileState",
    "StopUnit",
    "CleanUnit",
    "EnableUnitFiles",
    "Reload",
    "CleanUnit",
    "StartUnit",
];

#[test]
fn a_task_that_is_on_takes_a_new_schedule_unloaded_and_misses_no_later_time() {
    let bus = testbus::bus_with_no_services();
    zbus::block_on(async move {
        for (was, to) in changes_of_timing() {
            for waits in [false, true] {
                let what = format!("{was:?} to {to:?}, waits for the desktop: {waits}");
                let trial = Trial::new(&bus, was, Cut::None).await;
                {
                    let mut held = lock(&trial.held);
                    held.stamp = Some(true);
                    if waits && was.1 {
                        (held.active, held.since) = (false, 0);
                        (held.log_on, held.queued) = (true, true);
                    }
                }
                assert_eq!(trial.edit(to).await, Some(Ok(Edited::Done)), "{what}");
                let starts = to.0.catches_up();
                let steps = if starts { &STEPS[..] } else { &STEPS[..7] };
                assert_eq!(lock(&trial.held).calls, steps, "{what}");
                assert_eq!(units::read(&trial.dir, TIMER_NAME), Some(trial.edited(to)));
                lock(&trial.held).desktop_is_up();
                assert_eq!(trial.on_with(to, &what).await, Some("new"), "{what}");
                let held = lock(&trial.held);
                assert_eq!((held.active, held.runs), (starts, 0), "{what}: no run at the edit");
                assert!(!held.elapsed || !starts, "{what}: waits for its next time");
                let stamped = held.stamp == Some(false);
                assert!(stamped || !to.1, "{what}: a time missed from here on counts");
            }
        }
    });
}

#[test]
fn any_edit_of_an_earlier_builds_log_on_task_has_the_next_log_on_start_it() {
    let bus = testbus::bus_with_no_services();
    zbus::block_on(async move {
        let at_log_on = (units::Schedule::AtLogOn, false);
        let trial = Trial::new(&bus, at_log_on, Cut::None).await;
        let file = trial.dir.join(TIMER_NAME);
        let now = std::fs::read_to_string(&file).unwrap();
        let earlier = now
            .replace("PartOf=reprise-log-on.target\n", "")
            .replace("OnActiveSec=", "OnStartupSec=")
            .replace("reprise-log-on.target graphical-session.target", "timers.target");
        std::fs::write(&file, earlier).unwrap();
        lock(&trial.held).load();
        assert_eq!(trial.shown().await.schedule(false), "30 s after logging on");
        assert_eq!(trial.edit(at_log_on).await, Some(Ok(Edited::Done)));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), now);
        assert_eq!(lock(&trial.held).calls, STEPS[..7], "its link moves to the session");
        assert_eq!(trial.on_with(at_log_on, "edited").await, Some("new"));
        assert_eq!(lock(&trial.held).runs, 0);
        assert_eq!(trial.shown().await.schedule(false), "30 s after logging on");
    });
}

#[test]
fn enable_on_a_log_on_task_waits_for_the_next_log_on() {
    let bus = testbus::bus_with_no_services();
    zbus::block_on(async move {
        let trial = Trial::new(&bus, (units::Schedule::AtLogOn, false), Cut::None).await;
        disable(&trial.conn, None, TIMER_NAME, "enabled").await.unwrap();
        assert_eq!(trial.shown().await.status(), "Disabled");
        let folders = own(&trial.dir);
        turn_on(&trial.conn, Some(&folders), TIMER_NAME, "disabled").await.unwrap();
        assert_eq!(trial.shown().await.status(), "Ready");
        assert_eq!(lock(&trial.held).runs, 0);
        lock(&trial.held).next_log_on();
        assert_eq!(lock(&trial.held).runs, 1);
    });
}

#[test]
fn an_edit_cut_short_never_runs_the_task_nor_leaves_it_on_with_half_of_the_change() {
    let (old, new, off) = (Some("old"), Some("new"), None);
    let refused = || Some(Err("Access denied".to_string()));
    let left_off = |why: &str| Some(Err(tr!("edit-left-off", why = why)));
    let unloaded = || Some(Ok(Edited::Unloaded("Access denied".into())));
    let done = || Some(Ok(Edited::Done));
    // What the task is on with now and from the next log on. A window that died has no answer.
    let cuts = [
        (Cut::Dies(0), old, old, None),
        (Cut::Dies(1), old, off, None),
        (Cut::Dies(2), old, off, None),
        (Cut::Dies(3), old, off, None),
        (Cut::Dies(4), off, off, None),
        (Cut::Renamed(0), off, off, None),
        (Cut::Renamed(1), off, off, None),
        (Cut::Dies(5), off, off, None),
        (Cut::Dies(6), off, new, None),
        (Cut::Dies(7), off, new, None),
        (Cut::Dies(8), off, new, None),
        (Cut::Refused(1), old, old, refused()),
        (Cut::Refused(2), old, old, refused()),
        (Cut::Refused(3), old, old, refused()),
        (Cut::Refused(4), old, old, refused()),
        (Cut::Refused(5), new, new, done()),
        (Cut::Refused(6), off, off, unloaded()),
        (Cut::Refused(7), off, new, unloaded()),
        (Cut::Refused(8), new, new, done()),
        (Cut::Refused(9), off, new, unloaded()),
        (Cut::Gone(1), old, old, left_off("Access denied")),
        (Cut::Gone(2), old, off, left_off("Access denied")),
        (Cut::Gone(4), old, off, left_off("Access denied")),
        (Cut::Gone(6), off, off, unloaded()),
        (Cut::Unwritable, old, old, Some(Err(tr!("new-control")))),
        (Cut::Wanted, off, off, left_off(&tr!("edit-held"))),
    ];
    let bus = testbus::bus_with_no_services();
    zbus::block_on(async move {
        for (i, (was, to)) in changes_of_timing().into_iter().enumerate() {
            for (cut, now, later, told) in &cuts {
                if i > 0 && *cut == Cut::Wanted {
                    continue; // It takes the whole of TURN.
                }
                let what = format!("{was:?} to {to:?}, {cut:?}");
                let trial = Trial::new(&bus, was, *cut).await;
                let answer = trial.edit(to).await;
                let on = trial.on_with(to, &what).await;
                assert_eq!(lock(&trial.held).runs, 0, "{what}");
                if on.is_none() && *cut != Cut::Wanted {
                    let state = trial.shown().await.file_state;
                    turn_on(&trial.conn, Some(&own(&trial.dir)), TIMER_NAME, &state).await.unwrap();
                    assert_eq!(lock(&trial.held).runs, 0, "{what}, then Enable");
                    lock(&trial.held).linked = state == "enabled";
                }
                lock(&trial.held).next_log_on();
                let on_later = trial.on_with(to, &what).await;
                if i == 0 {
                    assert_eq!((on, on_later, &answer), (*now, *later, told), "{what}");
                }
            }
        }
    });
}

#[test]
fn with_no_session_bus_a_task_sent_is_refused() {
    let (cmds, rx) = channel();
    let (post, updates) = Poster::channel(repriseapp::waker());
    let create = Cmd::Create { task: new_task(), taken: Vec::new() };
    for cmd in [create.clone(), Cmd::End] {
        cmds.send(cmd).unwrap();
    }
    serve(rx, post, Default::default());
    let updates: Vec<Update> = updates.iter().collect();
    let [Update::Tasks(Err(why)), refused] = &updates[..] else { panic!("{updates:?}") };
    assert_eq!(*refused, Update::Refused(create, why.clone()));
}

#[test]
fn a_closed_window_waits_for_the_commands_it_sent() {
    let (cmds, rx) = channel();
    let (post, updates) = channel();
    let worker = spawn("test", move || {
        let sent: Vec<Cmd> = rx.iter().take_while(|c| *c != Cmd::End).collect();
        std::thread::sleep(Duration::from_millis(50));
        for cmd in sent {
            post.send(Update::Refused(cmd, "Access denied".into())).unwrap();
        }
    });
    let mut bus = Bus { cmds, updates, worker };
    let run = Cmd::Run("backup.service".into());
    bus.cmds.send(run.clone()).unwrap();
    assert_eq!(bus.end(), [Update::Refused(run, "Access denied".into())]);
}
