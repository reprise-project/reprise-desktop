//! The folders other people with an account on this computer opened for this one: a home folder
//! this user can open, and the folders directly in it that this user can also change, as most in
//! an open home folder can only be opened. One listing of each home folder of /etc/passwd, and
//! nothing below it.

use reprisebus::mutex::lock;
use reprisekit::tr;
use std::collections::HashMap;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};

/// How long a list waits for the home folders it asks, and how long an answer that came later than
/// that is not asked for again.
const WAIT: Duration = Duration::from_secs(2);

/// The home folders asked, the items looked at in each and the folders named of each, at most: a
/// person can put any number of them there.
const HOMES: usize = 64;
const ITEMS: usize = 4096;
const FOLDERS: usize = 64;

/// A folder of another person, by the name a list shows it under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub name: String,
    pub path: PathBuf,
}

/// The owner of a home folder and the folders in it to name; None for one that is not open.
type Home = Option<(u32, Vec<PathBuf>)>;

/// Told when a home folder gives a new answer after a list was shown without it.
pub struct Late {
    came: AtomicBool,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Late {
    /// `wake` runs on the thread that asked the home folder, so it only wakes the host's loop.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Arc<Late> {
        Arc::new(Late { came: AtomicBool::new(false), wake: Box::new(wake) })
    }

    pub fn tell(&self) {
        self.came.store(true, Ordering::Relaxed);
        (self.wake)();
    }

    pub fn take(&self) -> bool {
        self.came.swap(false, Ordering::Relaxed)
    }
}

#[derive(Default)]
struct Asked {
    /// Those to tell when its thread ends; None once it has.
    out: Option<Vec<Weak<Late>>>,
    /// Its last answer, which a list shows until the next one comes. None before the first, too.
    last: Home,
    /// When that came, if nobody waited for it any more.
    came: Option<Instant>,
}

/// Each home folder is asked by a thread of its own. One on a dead server holds it for good, so it
/// is not asked again and no list waits for it twice.
#[derive(Default)]
struct Homes(Mutex<HashMap<PathBuf, Asked>>);

impl Homes {
    /// `read` of each of `homes` that answers within `wait`, and the last answer of the rest.
    /// `late` is told when one of those then answers something else.
    fn ask(
        &'static self,
        homes: &[PathBuf],
        read: fn(&Path) -> Home,
        wait: Duration,
        late: &Arc<Late>,
    ) -> Vec<Home> {
        let (tx, rx) = channel();
        let mut waiting = 0;
        let mut asked = lock(&self.0);
        for home in homes {
            let known = asked.entry(home.clone()).or_default();
            if known.out.is_some() || known.came.is_some_and(|at| at.elapsed() < WAIT) {
                continue;
            }
            let (tx, at) = (tx.clone(), home.clone());
            let answer = move || {
                let answer = read(&at);
                let mut asked = lock(&self.0);
                let known = asked.entry(at).or_default();
                let told = known.out.take().unwrap_or_default();
                let differs = known.last != answer;
                known.last = answer;
                let in_time = tx.send(()).is_ok();
                known.came = (!in_time).then(Instant::now);
                drop(asked);
                if differs {
                    told.iter().filter_map(Weak::upgrade).for_each(|l| l.tell());
                }
            };
            let thread = std::thread::Builder::new().name("home-folder".into());
            match thread.spawn(answer) {
                Ok(_) => {
                    waiting += 1;
                    known.out = Some(Vec::new());
                }
                Err(e) => log::warn!("reprisefs: cannot start a thread for a home folder: {e}"),
            }
        }
        drop(asked);
        let until = Instant::now() + wait;
        while waiting > 0
            && let left = until.saturating_duration_since(Instant::now())
            && rx.recv_timeout(left).is_ok()
        {
            waiting -= 1;
        }
        // An answer is noted and sent under the lock, so it is either in here or finds nobody waiting.
        let mut asked = lock(&self.0);
        drop(rx);
        let mut answer = |home: &PathBuf| {
            let known = asked.get_mut(home)?;
            if let Some(told) = &mut known.out {
                told.retain(|l| l.strong_count() > 0 && l.as_ptr() != Arc::as_ptr(late));
                told.push(Arc::downgrade(late));
            }
            known.last.clone()
        };
        homes.iter().map(&mut answer).collect()
    }
}

/// Waits [`WAIT`] at most, so not for an event loop. A home folder that has not answered by then
/// gives its last answer, and `late` is told of a new one.
pub fn by_others(late: &Arc<Late>) -> Vec<Opened> {
    static HOMES: LazyLock<Homes> = LazyLock::new(Homes::default);
    let passwd = crate::ops::read_regular(Path::new("/etc/passwd"), 1 << 20).unwrap_or_default();
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    let read = |homes: &[PathBuf]| HOMES.ask(homes, open_home, WAIT, late);
    of(&String::from_utf8_lossy(&passwd), me, read)
}

pub(crate) struct Person {
    pub(crate) uid: u32,
    login: String,
    name: String,
    home: PathBuf,
}

/// The people of `passwd`: the accounts useradd gives a person that may log on.
pub(crate) fn people(passwd: &str) -> Vec<Person> {
    let person = |line: &str| {
        let f: Vec<&str> = line.split(':').collect();
        let [login, _, uid, _, gecos, home, shell] = f[..] else {
            return None;
        };
        let logs_on = !(shell.ends_with("/nologin") || shell.ends_with("/false"));
        let uid = uid.parse().ok()?;
        ((1000..60000).contains(&uid) && logs_on && home.starts_with('/')).then_some(Person {
            uid,
            login: login.into(),
            name: crate::sysinfo::display_name(login, gecos)?,
            home: home.into(),
        })
    };
    passwd.lines().filter_map(person).collect()
}

/// What `me` can open of the people in `passwd`; nothing for root, who can open all.
fn of(passwd: &str, me: u32, read: impl FnOnce(&[PathBuf]) -> Vec<Home>) -> Vec<Opened> {
    if me == 0 {
        return Vec::new();
    }
    let people = people(passwd);
    // Anyone may pick a full name that is another account's.
    let shown = |p: &Person| {
        let same = |o: &&Person| o.name == p.name || o.login == p.name && o.uid != p.uid;
        match people.iter().filter(same).count() {
            1 => p.name.clone(),
            _ => p.login.clone(),
        }
    };
    let others: Vec<&Person> = (people.iter().filter(|p| p.uid != me)).take(HOMES).collect();
    let homes: Vec<PathBuf> = others.iter().map(|p| p.home.clone()).collect();
    let read = read(&homes);
    let mut out = Vec::new();
    for (person, folders) in others.iter().zip(read) {
        let Some((_, folders)) = folders.filter(|(uid, _)| *uid == person.uid) else {
            continue;
        };
        let user = shown(person);
        out.push(Opened {
            name: tr!("places-home-of", user = user.as_str()),
            path: person.home.clone(),
        });
        out.extend(folders.into_iter().map(|path| {
            let folder = path.file_name().unwrap_or_default().to_string_lossy();
            Opened {
                name: tr!("places-folder-of", folder = folder.as_ref(), user = user.as_str()),
                path,
            }
        }));
    }
    out
}

/// The owner of the home folder `home` and the folders of theirs directly in it that this process
/// can change; None for a home folder it can't open. Hidden ones and links are passed over.
fn open_home(home: &Path) -> Home {
    let meta = std::fs::metadata(home).ok().filter(|m| m.is_dir())?;
    if !may(home, libc::R_OK | libc::X_OK) {
        return None;
    }
    let items = std::fs::read_dir(home).ok()?.take(ITEMS).flatten();
    let mut folders: Vec<PathBuf> = items
        .filter(|it| !it.file_name().as_bytes().starts_with(b"."))
        .filter(|it| it.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|it| it.metadata().is_ok_and(|m| m.uid() == meta.uid()))
        .map(|it| it.path())
        .filter(|dir| may(dir, libc::R_OK | libc::W_OK | libc::X_OK))
        .take(FOLDERS)
        .collect();
    folders.sort();
    Some((meta.uid(), folders))
}

/// By its effective ids, groups and the item's ACL.
fn may(path: &Path, what: libc::c_int) -> bool {
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is NUL-terminated and outlives the call.
    unsafe { libc::faccessat(libc::AT_FDCWD, path.as_ptr(), what, libc::AT_EACCESS) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::AtomicUsize;

    fn folder(path: &Path, mode: u32) {
        std::fs::create_dir(path).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Who reads the list: another account than the folders' owner.
    const ME: u32 = 1999;

    #[test]
    fn an_open_home_folder_is_listed_with_the_folders_in_it_that_one_can_change() {
        // SAFETY: geteuid has no preconditions.
        let owner = unsafe { libc::geteuid() };
        if !(1000..60000).contains(&owner) {
            eprintln!("SKIPPED: not a person's account");
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let at = |name: &str| t.path().join(name);
        folder(&at("max"), 0o755);
        for (name, mode) in [("Flat", 0o777), ("Music", 0o555), (".cache", 0o777)] {
            folder(&at("max").join(name), mode);
        }
        folder(&at("max/Flat/deeper"), 0o777);
        std::fs::write(at("max/list"), "").unwrap();
        std::os::unix::fs::symlink(at("max/Flat"), at("max/link")).unwrap();
        let line = |login: &str, uid: u32, name: &str, home: &str| {
            format!("{login}:x:{uid}:100:{name}:{}:/bin/bash\n", at(home).display())
        };
        let read = |homes: &[PathBuf]| homes.iter().map(|h| open_home(h)).collect::<Vec<_>>();
        let list = |passwd: &str| -> Vec<(String, PathBuf)> {
            let all = of(passwd, ME, read).into_iter();
            all.map(|o| (o.name, o.path)).collect()
        };
        let max = line("max", owner, "Max Weber,,,", "max");
        let want = [
            ("Max Weber's Home".to_string(), at("max")),
            ("Flat (Max Weber)".to_string(), at("max/Flat")),
        ];
        assert_eq!(list(&max), want);

        // Its owner is another than the account that names it.
        assert_eq!(list(&line("eve", owner - 1, "Eve", "max")), []);
        assert_eq!(list(&line("gone", owner, "Gone", "nowhere")), []);
        let system = max.replace("/bin/bash", "/usr/sbin/nologin");
        assert_eq!(list(&system), []);
        assert_eq!(of(&max, owner, read), [], "one's own");
        assert_eq!(of(&max, 0, read), [], "root can open all");

        let twin = max.clone() + &line("mallory", ME, "Max Weber", "none");
        assert_eq!(list(&twin)[0].0, "max's Home", "a full name two accounts have");

        std::fs::set_permissions(at("max"), std::fs::Permissions::from_mode(0o311)).unwrap();
        assert_eq!(list(&max), [], "a home folder that cannot be listed");
    }

    #[test]
    fn a_home_folder_that_does_not_answer_is_asked_once_and_joins_the_list_when_it_does() {
        static HOMES: LazyLock<Homes> = LazyLock::new(Homes::default);
        static DEAD: Mutex<()> = Mutex::new(());
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        fn read(home: &Path) -> Home {
            if home == Path::new("/dead") {
                ASKED.fetch_add(1, Ordering::Relaxed);
                drop(DEAD.lock());
            }
            Some((1000, vec![home.join("Flat")]))
        }
        let flat = |home: &str| Some((1000, vec![Path::new(home).join("Flat")]));
        let homes = ["/dead", "/live"].map(PathBuf::from);
        let (tx, woken) = channel();
        let late = Late::new(move || _ = tx.send(()));
        let ask = |wait| HOMES.ask(&homes, read, wait, &late);

        let hung = DEAD.lock().unwrap();
        assert_eq!(ask(Duration::from_millis(200)), [None, flat("/live")]);
        let start = Instant::now();
        for _ in 0..20 {
            assert_eq!(ask(Duration::from_secs(60)), [None, flat("/live")]);
        }
        assert!(start.elapsed() < Duration::from_secs(60), "no wait for it again");
        assert_eq!(ASKED.load(Ordering::Relaxed), 1, "one thread for it");
        assert!(!late.take());

        drop(hung);
        woken.recv_timeout(Duration::from_secs(60)).expect("a wake");
        assert!(late.take());
        assert_eq!(ask(Duration::from_secs(60)), [flat("/dead"), flat("/live")]);
        assert!(woken.try_recv().is_err(), "told once");
    }

    #[test]
    fn a_list_that_finds_a_home_folder_asked_already_is_told_of_its_answer() {
        static HOMES: LazyLock<Homes> = LazyLock::new(Homes::default);
        static SLOW: Mutex<()> = Mutex::new(());
        fn read(_: &Path) -> Home {
            drop(SLOW.lock());
            Some((1000, Vec::new()))
        }
        let homes = [PathBuf::from("/slow")];
        let long = Duration::from_secs(60);
        let hung = SLOW.lock().unwrap();
        std::thread::scope(|s| {
            let first = s.spawn(|| HOMES.ask(&homes, read, long, &Late::new(|| {})));
            while lock(&HOMES.0).is_empty() {
                std::thread::yield_now();
            }
            let (tx, woken) = channel();
            let late = Late::new(move || _ = tx.send(()));
            assert_eq!(HOMES.ask(&homes, read, long, &late), [None]);
            drop(hung);
            assert_eq!(first.join().unwrap(), [Some((1000, Vec::new()))]);
            woken.recv_timeout(long).expect("told");
        });
    }

    #[test]
    fn a_slow_home_folder_keeps_its_rows_and_tells_only_of_a_change() {
        static HOMES: LazyLock<Homes> = LazyLock::new(Homes::default);
        static SLOW: Mutex<()> = Mutex::new(());
        static FOLDERS_IN_IT: AtomicUsize = AtomicUsize::new(1);
        fn read(home: &Path) -> Home {
            drop(SLOW.lock());
            let count = FOLDERS_IN_IT.load(Ordering::Relaxed);
            Some((1000, vec![home.join("Flat"); count]))
        }
        let has = |count| Some((1000, vec![PathBuf::from("/slow/Flat"); count]));
        let homes = [PathBuf::from("/slow")];
        let (tx, woken) = channel();
        let late = Late::new(move || _ = tx.send(()));
        let long = Duration::from_secs(60);
        // One round: a list that stops waiting, and then the answer.
        let round = || {
            let hung = SLOW.lock().unwrap();
            for known in lock(&HOMES.0).values_mut() {
                known.came = None;
            }
            let shown = HOMES.ask(&homes, read, Duration::from_millis(50), &late).remove(0);
            drop(hung);
            let start = Instant::now();
            while lock(&HOMES.0)[&homes[0]].out.is_some() && start.elapsed() < long {
                std::thread::sleep(Duration::from_millis(5));
            }
            shown
        };
        assert_eq!(round(), None);
        woken.recv_timeout(long).expect("told of the first answer");
        for _ in 0..3 {
            assert_eq!(round(), has(1), "the last answer stays");
        }
        assert!(woken.try_recv().is_err(), "nothing new to tell");
        FOLDERS_IN_IT.store(2, Ordering::Relaxed);
        assert_eq!(round(), has(1));
        woken.recv_timeout(long).expect("told of the change");
        assert_eq!(round(), has(2));
    }

    #[test]
    fn a_home_folder_of_two_accounts_is_its_owners() {
        static HOMES: LazyLock<Homes> = LazyLock::new(Homes::default);
        let passwd = "ann:x:1001:100:Ann:/shared:/bin/sh\nbob:x:1002:100:Bob:/shared:/bin/sh\n";
        let late = Late::new(|| {});
        let bobs = |_: &Path| Some((1002, Vec::new()));
        let read = |homes: &[PathBuf]| HOMES.ask(homes, bobs, Duration::from_secs(60), &late);
        let all = of(passwd, ME, read);
        let names: Vec<&str> = all.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["Bob's Home"]);
    }
}
