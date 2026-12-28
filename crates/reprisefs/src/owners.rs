//! Whose files a delete takes: what in it belongs to other people of this computer.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reprisekit::tr;

use crate::bincap::ConfirmKind;

/// How long [`others_than`] looks: a delete's question waits for it.
const LOOK: Duration = Duration::from_millis(500);

/// Characters of an account's name a sentence shows.
const NAME_MAX: usize = 40;

/// The other people whose files a delete takes, and how many files they are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Others {
    /// By full name, the one with the most files first. With no file of theirs, the owners of the
    /// folders picked, else of the folders in them.
    pub people: Vec<String>,
    pub files: u64,
    /// With no file of theirs and no folder picked: their folders deeper in.
    pub inner: u64,
    /// More may be theirs: a folder of theirs cannot be read, or there was too much to look at.
    pub at_least: bool,
}

/// What in `paths`, with everything in their folders, belongs to people other than this process's.
pub fn others(paths: &[PathBuf]) -> Others {
    others_than(paths, rustix::process::geteuid().as_raw())
}

/// [`others`] for the person with the user ID `me`. Links are not followed. A network drive's
/// numbers are another computer's people, so it is left out.
pub fn others_than(paths: &[PathBuf], me: u32) -> Others {
    let own = me == rustix::process::geteuid().as_raw();
    let mounts = std::fs::read("/proc/self/mounts").unwrap_or_default();
    let passwd = crate::ops::read_regular(Path::new("/etc/passwd"), 1 << 20).unwrap_or_default();
    Look {
        me,
        own,
        alone: own && alone(&String::from_utf8_lossy(&passwd), me),
        person,
        network: crate::places::network_mounts(mounts),
        until: Instant::now() + LOOK,
        named: HashMap::new(),
        files: HashMap::new(),
        folders: HashMap::new(),
        inner: HashMap::new(),
        at_least: false,
    }
    .over(paths)
}

/// The folders next to `home` that are `uid`'s too, such as a deleted account's that it was given.
/// Those on a network drive are left out, as in [`others_than`].
pub fn beside(home: &Path, uid: u32) -> Vec<PathBuf> {
    let mounts = std::fs::read("/proc/self/mounts").unwrap_or_default();
    let network = crate::places::network_mounts(mounts);
    let around = home.parent().filter(|p| !p.ancestors().any(|a| network.contains(a)));
    let mut found: Vec<PathBuf> = (around.and_then(|p| std::fs::read_dir(p).ok()))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path() != home && !network.contains(&e.path()))
        .filter(|e| e.metadata().is_ok_and(|m| m.is_dir() && m.uid() == uid))
        .map(|e| e.path())
        .collect();
    found.sort();
    found
}

/// The full name of `uid`'s account as a sentence shows it; None without one.
pub(crate) fn account_name(uid: u32) -> Option<String> {
    let name = crate::names::shown_line(&crate::sysinfo::full_name(uid)?, NAME_MAX);
    (!name.trim().is_empty()).then_some(name)
}

/// Who `uid` is to a delete, by number without an account; None for the system's own accounts.
fn person(uid: u32) -> Option<String> {
    // systemd gives 61184 to 65519 to services as they run; 65534 is nobody.
    if uid < 1000 || (61184..=65535).contains(&uid) {
        return None;
    }
    Some(account_name(uid).unwrap_or_else(|| tr!("delete-others-nameless", uid = uid)))
}

fn alone(passwd: &str, me: u32) -> bool {
    matches!(&crate::opened::people(passwd)[..], [p] if p.uid == me)
}

struct Look<P> {
    me: u32,
    /// `me` is who looks. Else a folder closed to this process may hold files of others, whoever's
    /// it is.
    own: bool,
    /// This computer has no other person, so what was not looked at is nobody else's.
    alone: bool,
    person: P,
    network: HashSet<PathBuf>,
    until: Instant,
    /// Each owner met, by name if a person other than `me`.
    named: HashMap<u32, Option<String>>,
    /// Files per person, folders among the paths themselves, and folders in those.
    files: HashMap<String, u64>,
    folders: HashMap<String, u64>,
    inner: HashMap<String, u64>,
    at_least: bool,
}

impl<P: Fn(u32) -> Option<String>> Look<P> {
    fn over(mut self, paths: &[PathBuf]) -> Others {
        for path in paths {
            if path.ancestors().any(|a| self.network.contains(a)) {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(path) else {
                continue;
            };
            if meta.is_dir()
                && let Some(name) = self.owner(meta.uid())
            {
                *self.folders.entry(name).or_default() += 1;
            }
            self.count(path, &meta);
        }
        let files: u64 = self.files.values().sum();
        let (theirs, inner) = match (files, self.folders.is_empty()) {
            (0, true) => (self.inner.clone(), self.inner.values().sum()),
            (0, false) => (self.folders, 0),
            _ => (self.files, 0),
        };
        let mut people: Vec<(String, u64)> = theirs.into_iter().collect();
        people.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Others {
            // A drive can bring files of a person of another computer.
            at_least: self.at_least && !(self.alone && people.is_empty()),
            people: people.into_iter().map(|(name, _)| name).collect(),
            files,
            inner,
        }
    }

    fn count(&mut self, path: &Path, meta: &std::fs::Metadata) {
        let owner = self.owner(meta.uid());
        if !meta.is_dir() {
            if let Some(name) = owner {
                *self.files.entry(name).or_default() += 1;
            }
            return;
        }
        if self.network.contains(path) {
            return;
        }
        let Ok(inside) = std::fs::read_dir(path) else {
            self.at_least |= owner.is_some() || !self.own;
            return;
        };
        for e in inside.flatten() {
            if Instant::now() >= self.until {
                self.at_least = true;
                return;
            }
            if let Ok(meta) = e.metadata() {
                let path = e.path();
                if meta.is_dir()
                    && !self.network.contains(&path)
                    && let Some(name) = self.owner(meta.uid())
                {
                    *self.inner.entry(name).or_default() += 1;
                }
                self.count(&path, &meta);
            }
        }
    }

    fn owner(&mut self, uid: u32) -> Option<String> {
        if uid == self.me {
            return None;
        }
        let person = &self.person;
        self.named.entry(uid).or_insert_with(|| person(uid)).clone()
    }
}

impl Others {
    /// Whether a delete asks whatever `confirm` says: something is another's, or may be.
    pub fn ask(&self) -> bool {
        !self.people.is_empty() || self.at_least
    }

    /// `text`, led by whose files the delete takes and what could not be looked at.
    pub fn lead(&self, kind: ConfirmKind, text: String) -> String {
        let many = if kind == ConfirmKind::Multiple { "yes" } else { "no" };
        let unseen = (self.at_least).then(|| tr!("delete-others-unseen", many = many));
        let lead = match (self.whose(kind, many), unseen) {
            (Some(whose), Some(unseen)) => {
                tr!("delete-lead-join", first = whose.as_str(), then = unseen.as_str())
            }
            (Some(lead), None) | (None, Some(lead)) => lead,
            (None, None) => return text,
        };
        tr!("delete-prompt-lead", lead = lead.as_str(), question = text.as_str())
    }

    pub fn names(&self) -> Option<String> {
        let [first, rest @ ..] = &self.people[..] else {
            return None;
        };
        Some(tr!(
            "delete-others-people",
            first = first.as_str(),
            second = rest.first().map_or("", String::as_str),
            others = rest.len()
        ))
    }

    fn whose(&self, kind: ConfirmKind, many: &str) -> Option<String> {
        let people = self.names()?;
        let (people, count) = (people.as_str(), self.files);
        Some(match (kind, count) {
            (ConfirmKind::File, _) => tr!("delete-others-file", people = people),
            (_, 0) if self.inner > 0 => {
                tr!("delete-others-inside", many = many, people = people, count = self.inner)
            }
            (ConfirmKind::Folder, 0) => tr!("delete-others-folder", people = people),
            (ConfirmKind::Multiple, 0) => tr!("delete-others-folders", people = people),
            (ConfirmKind::Folder, _) => {
                tr!("delete-others-in-folder", people = people, count = count)
            }
            (ConfirmKind::Multiple, _) => {
                tr!("delete-others-among", people = people, count = count)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// What in `paths` is another's, for one who owns nothing of it.
    fn look(paths: &[PathBuf], network: &[&Path]) -> Others {
        look_until(paths, network, Instant::now() + Duration::from_secs(60))
    }

    fn look_until(paths: &[PathBuf], network: &[&Path], until: Instant) -> Others {
        let owner = rustix::process::geteuid().as_raw();
        Look {
            me: owner + 1,
            own: true,
            alone: false,
            person: |uid| (uid == owner).then(|| "Ann".to_string()),
            network: network.iter().map(|p| p.to_path_buf()).collect(),
            until,
            named: HashMap::new(),
            files: HashMap::new(),
            folders: HashMap::new(),
            inner: HashMap::new(),
            at_least: false,
        }
        .over(paths)
    }

    #[test]
    fn every_file_of_another_in_what_goes_is_counted() {
        let t = tempfile::tempdir().expect("a temp dir");
        let at = |p: &str| t.path().join(p);
        std::fs::create_dir_all(at("flat/deep")).expect("mkdir");
        std::fs::create_dir(at("empty")).expect("mkdir");
        for name in ["flat/a.txt", "flat/deep/b.txt", "c.txt"] {
            std::fs::write(at(name), "").expect("write");
        }
        std::os::unix::fs::symlink(at("flat"), at("flat/link")).expect("link");
        let ann = |files| Others { people: vec!["Ann".into()], files, ..Default::default() };
        assert_eq!(look(&[at("flat")], &[]), ann(3), "a link is one file");
        assert_eq!(look(&[at("flat"), at("c.txt")], &[]), ann(4));
        assert_eq!(look(&[at("empty")], &[]), ann(0), "the folder is hers");
        assert_eq!(look(&[at("flat/deep")], &[t.path()]), Others::default());
        assert_eq!(look(&[at("flat")], &[&at("flat/deep")]), ann(2));

        assert_eq!(others(&[at("flat")]), Others::default(), "all mine");
    }

    #[test]
    fn the_question_is_led_by_whose_files_go_and_how_many() {
        let said = |kind, people: &[&str], files, at_least| {
            let people = people.iter().map(|p| p.to_string()).collect();
            let others = Others { people, files, inner: 0, at_least };
            others.lead(kind, "Sure?".into())
        };
        use ConfirmKind::{File, Folder, Multiple};
        assert_eq!(said(File, &[], 0, false), "Sure?");
        assert_eq!(said(File, &["Ann"], 1, false), "This file belongs to Ann. Sure?");
        assert_eq!(said(Folder, &["Ann"], 0, false), "This folder belongs to Ann. Sure?");
        assert_eq!(
            said(Folder, &["Ann", "Bob"], 1204, false),
            "1,204 files in this folder belong to Ann and Bob. Sure?"
        );
        assert_eq!(
            said(Folder, &["Ann"], 1, true),
            "1 file in this folder belongs to Ann. Not everything in this folder could be looked at, so it may hold files of other people. Sure?"
        );
        assert_eq!(
            said(Multiple, &["Ann", "Bob", "Cy"], 3, false),
            "3 files among these items belong to Ann and 2 others. Sure?"
        );
        assert_eq!(
            said(Multiple, &["Ann"], 0, false),
            "Some of these folders belong to Ann. Sure?"
        );
    }

    #[test]
    fn a_folder_of_another_deeper_in_and_what_was_not_looked_at_are_told() {
        let t = tempfile::tempdir().expect("a temp dir");
        let at = |p: &str| t.path().join(p);
        std::fs::create_dir_all(at("mine/hers")).expect("mkdir");
        let mode = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(at("mine/hers"), mode).expect("chmod");
        };
        let owner = rustix::process::geteuid().as_raw();
        let in_mine = |network: &[&Path]| {
            let mut look = Look {
                me: owner + 1,
                own: true,
                alone: false,
                person: |_| Some("Ann".to_string()),
                network: network.iter().map(|p| p.to_path_buf()).collect(),
                until: Instant::now() + Duration::from_secs(60),
                named: HashMap::new(),
                files: HashMap::new(),
                folders: HashMap::new(),
                inner: HashMap::new(),
                at_least: false,
            };
            let mine = std::fs::symlink_metadata(at("mine")).expect("stat");
            look.count(&at("mine"), &mine);
            look.over(&[])
        };
        mode(0);
        let (closed, share) = (in_mine(&[]), in_mine(&[&at("mine/hers")]));
        mode(0o755);
        assert_eq!(share, Others::default(), "a share mounted in it");
        assert_eq!((closed.inner, closed.files, closed.at_least), (1, 0, true));
        assert!(closed.ask());
        assert_eq!(
            closed.lead(ConfirmKind::Folder, "Sure?".into()),
            "1 folder in this folder belongs to Ann. Not everything in this folder could be looked at, so it may hold files of other people. Sure?"
        );

        let past = Instant::now();
        let cut = look_until(&[at("mine")], &[], past);
        assert!(cut.at_least && cut.ask());
        let nobody = Others { at_least: true, ..Default::default() };
        assert!(nobody.ask());
        assert_eq!(
            nobody.lead(ConfirmKind::Multiple, "Sure?".into()),
            "Not everything in these items could be looked at, so they may hold files of other people. Sure?"
        );
        assert!(!Others::default().ask());
    }

    #[test]
    fn a_look_cut_off_says_nothing_where_nobody_else_has_an_account() {
        let jan = "root:x:0:0::/root:/bin/bash\njan:x:1000:1000:Jan:/home/jan:/bin/bash\nnobody:x:65534:65534::/:/usr/bin/nologin\n";
        let two = format!("{jan}ann:x:1001:1001:Ann:/home/ann:/bin/bash\n");
        assert!(alone(jan, 1000));
        assert!(!alone(jan, 1001) && !alone(&two, 1000));

        let t = tempfile::tempdir().expect("a temp dir");
        std::fs::write(t.path().join("a.txt"), "").expect("write");
        let owner = rustix::process::geteuid().as_raw();
        let cut = |alone, name: Option<&str>| {
            Look {
                me: owner + 1,
                own: true,
                alone,
                person: |_| name.map(str::to_string),
                network: HashSet::new(),
                until: Instant::now(),
                named: HashMap::new(),
                files: HashMap::new(),
                folders: HashMap::new(),
                inner: HashMap::new(),
                at_least: false,
            }
            .over(&[t.path().to_path_buf()])
        };
        assert_eq!(cut(true, None), Others::default());
        assert!(!cut(true, None).ask() && cut(false, None).ask());
        assert!(cut(true, Some("Ann")).at_least, "a drive brought hers");
    }

    #[test]
    fn a_folder_next_to_the_home_is_found_by_its_owner() {
        let t = tempfile::tempdir().expect("a temp dir");
        let at = |p: &str| t.path().join(p);
        for name in ["anna", "ben/docs", "bea"] {
            std::fs::create_dir_all(at(name)).expect("mkdir");
        }
        std::fs::write(at("a.txt"), "").expect("write");
        std::os::unix::fs::symlink(at("ben"), at("link")).expect("link");
        let me = rustix::process::geteuid().as_raw();
        assert_eq!(beside(&at("anna"), me), [at("bea"), at("ben")]);
        assert_eq!(beside(&at("anna"), me + 1), [] as [PathBuf; 0]);
    }

    #[test]
    fn a_folder_of_the_person_asked_about_may_hold_more_where_it_is_closed() {
        let t = tempfile::tempdir().expect("a temp dir");
        let home = t.path().join("home");
        std::fs::create_dir(&home).expect("mkdir");
        let mode = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(&home, mode).expect("chmod");
        };
        let closed = |own| {
            Look {
                me: rustix::process::geteuid().as_raw(),
                own,
                alone: false,
                person: |_| None,
                network: HashSet::new(),
                until: Instant::now() + Duration::from_secs(60),
                named: HashMap::new(),
                files: HashMap::new(),
                folders: HashMap::new(),
                inner: HashMap::new(),
                at_least: false,
            }
            .over(std::slice::from_ref(&home))
            .at_least
        };
        mode(0);
        let (by_me, by_another) = (closed(true), closed(false));
        mode(0o755);
        assert!(!by_me && by_another);
        assert!(!closed(false), "an open one");
    }

    #[test]
    fn an_id_without_an_account_is_named_by_number_and_a_service_not_at_all() {
        assert_eq!(person(4_100_000_000).as_deref(), Some("user ID 4100000000"));
        assert_eq!(person(999), None);
        assert_eq!(person(65534), None, "nobody");
    }
}
