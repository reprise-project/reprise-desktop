use super::*;
use crate::props::{AttrMoves, set_read_only, write_item};
use crate::removal::{Removal, RemoveEvent, RemoveJob, Removed};
use crate::rights::{Rights, own_list};
use crate::undo::Since;
use Access::{Change as Edit, None as No, Open};
use std::os::unix::fs::{PermissionsExt, symlink};

const FILE: u32 = libc::S_IFREG;
const DIR: u32 = libc::S_IFDIR;

fn others(access: Access) -> Change {
    Change { others: Some(access), ..Default::default() }
}

fn both(access: Access) -> Change {
    Change { group: Some(access), others: Some(access) }
}

/// With everything inside, outside of any home folder.
fn pick(path: &Path, change: Change) -> Picked {
    Picked {
        change,
        inside: true,
        items: Arc::new(std::fs::symlink_metadata(path).iter().map(as_read).collect()),
        stays: Arc::new(Stays::default().into()),
        umask: 0o022,
    }
}

fn as_read(meta: &std::fs::Metadata) -> (FileId, Known) {
    Known::of(ItemId::with_birth(meta))
}

fn allow(path: &Path, change: Change) -> io::Result<()> {
    allow_picked(path, &pick(path, change))
}

fn allow_picked(path: &Path, picked: &Picked) -> io::Result<()> {
    picked.check(path)?.allow()
}

fn allow_inside(path: &Path, change: Change, m: &Meter) -> io::Result<Allowed> {
    super::allow_inside(path, &pick(path, change), true, m)
}

fn mode(p: &Path) -> u32 {
    std::fs::symlink_metadata(p).unwrap().mode() & MODE
}

fn chmod(p: &Path, mode: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn file(p: &Path, mode: u32) {
    std::fs::write(p, "x").unwrap();
    chmod(p, mode);
}

fn folder(p: &Path, mode: u32) {
    std::fs::create_dir(p).unwrap();
    chmod(p, mode);
}

/// False, with a line on stderr, where the drive keeps no ACLs.
fn give_list(p: &Path, named: u8, mask: u8) -> bool {
    let mut acl = 2u32.to_le_bytes().to_vec();
    for (tag, rights, id) in [
        (0x01u16, 6, u32::MAX),
        (0x02, named, 12345),
        (0x04, 4, u32::MAX),
        (0x10, mask, u32::MAX),
        (0x20, 0, u32::MAX),
    ] {
        acl.extend(tag.to_le_bytes());
        acl.extend(u16::from(rights).to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    let (path, name) = (at::c_path(p).unwrap(), c"system.posix_acl_access");
    // SAFETY: both names are NUL-terminated and `acl` is readable for its length.
    let rc =
        unsafe { libc::setxattr(path.as_ptr(), name.as_ptr(), acl.as_ptr().cast(), acl.len(), 0) };
    if rc != 0 {
        eprintln!("SKIPPED: no ACLs ({})", io::Error::last_os_error());
    }
    rc == 0
}

#[test]
fn a_folder_its_group_can_write_is_the_users_alone_only_by_a_private_group_and_no_acl() {
    use crate::rights::only_ours;
    let t = tempfile::tempdir().unwrap();
    let meta = std::fs::metadata(t.path()).unwrap();
    let (uid, gid) = (meta.uid(), meta.gid());
    assert!(only_ours(t.path(), uid));
    chmod(t.path(), 0o775);
    let private = crate::sysinfo::is_private_group(uid, gid);
    assert_eq!(only_ours(t.path(), uid), private);
    if give_list(t.path(), 7, 7) {
        assert!(!only_ours(t.path(), uid), "account 12345 can write too");
        assert!(give_list(t.path(), 7, 5));
        assert!(only_ours(t.path(), uid), "nobody past a mask without write");
    }
}

fn undone(undo: &Undoable) -> crate::undo::Reversed {
    let mut out = Default::default();
    undo.reverse(None, &[], false, Since::Copied, &mut out).unwrap();
    out
}

fn names(kept: &[(PathBuf, Kept)]) -> Vec<(&str, &Kept)> {
    let mut all: Vec<_> = kept.iter().map(|(p, k)| (p.to_str().unwrap(), k)).collect();
    all.sort_by_key(|(p, _)| *p);
    all
}

#[test]
fn each_choice_writes_its_bits_and_no_more_than_the_owner_has() {
    for (was, access, left) in [
        (FILE | 0o600, Open, 0o644),
        (FILE | 0o600, Edit, 0o666),
        (FILE | 0o666, No, 0o600),
        (FILE | 0o666, Open, 0o644),
        (FILE | 0o700, Open, 0o755),
        (FILE | 0o700, Edit, 0o777),
        (FILE | 0o755, No, 0o700),
        (FILE | 0o655, Open, 0o644),
        (FILE | 0o400, Edit, 0o444),
        (FILE | 0o4700, Open, 0o4744),
        (FILE | 0o2711, Edit, 0o2777),
        (FILE | 0o6755, No, 0o6700),
        (DIR | 0o700, Open, 0o755),
        (DIR | 0o600, Open, 0o655),
        (DIR | 0o700, Edit, 0o777),
        (DIR | 0o500, Edit, 0o555),
        (DIR | 0o3777, No, 0o3700),
        (DIR | 0o3700, Edit, 0o3777),
    ] {
        assert_eq!(both(access).applied(was), left, "{was:o} {access:?}");
    }
    assert_eq!(others(Open).applied(FILE | 0o660), 0o664);
    let group = Change { group: Some(No), others: None };
    assert_eq!(group.applied(FILE | 0o666), 0o606);
}

fn choices(modes: &[(u32, u32)]) -> Choices {
    let item = |&(mode, back): &(u32, u32)| Item { mode, back, group: 7, for_new: ForNew::Umask };
    Choices {
        items: modes.iter().map(item).collect(),
        ids: Arc::default(),
        group: Some(1),
        own_list: false,
        fixed: None,
        home: false,
        closed: Vec::new(),
        umask: 0o022,
    }
}

#[test]
fn a_choice_shows_the_mode_with_read_only_as_the_page_has_it() {
    let is = |group, others| [Shown::Is(group), Shown::Is(others)];
    for (mode, want) in [
        (FILE | 0o664, is(Edit, Open)),
        (FILE | 0o750, is(Open, No)),
        (DIR | 0o775, is(Edit, Open)),
        (DIR | 0o720, is(No, No)),
        (
            DIR | 0o741,
            [
                Shown::Other("see item names".into()),
                Shown::Other("open items known by name".into()),
            ],
        ),
        (
            FILE | 0o621,
            [Shown::Other("change, but not open".into()), Shown::Other("run, but not open".into())],
        ),
    ] {
        assert_eq!(choices(&[(mode, 0)]).shown(None), want, "{mode:o}");
    }
    let open = choices(&[(FILE | 0o664, 0)]);
    assert_eq!(open.shown(Some(true)), is(Open, Open));
    assert!(!open.read_only(None) && open.read_only(Some(true)));
    let locked = choices(&[(FILE | 0o444, 0o020)]);
    assert_eq!(locked.shown(None), is(Open, Open));
    assert_eq!(locked.shown(Some(false)), is(Edit, Open));
    assert!(locked.read_only(None) && !locked.read_only(Some(false)));
    let two = choices(&[(FILE | 0o664, 0), (FILE | 0o644, 0)]);
    assert_eq!(two.shown(None), [Shown::Differs, Shown::Is(Open)]);
}

#[test]
fn a_file_of_another_person_and_a_link_keep_their_rights() {
    let t = tempfile::tempdir().unwrap();
    let theirs = Path::new("/etc/passwd");
    if euid() != 0 {
        let e = allow(theirs, both(Access::Change)).unwrap_err();
        assert_eq!(e.to_string(), Kept::NotYours.why());
        let rights = Rights::read(theirs).unwrap();
        let choices = rights.choices().unwrap();
        assert_eq!(choices.enabled(), [false; 2]);
        assert_eq!(choices.notes(), [("Only the owner can change this.".into(), 0)]);
    }
    let (target, link) = (t.path().join("target"), t.path().join("link"));
    file(&target, 0o600);
    symlink(&target, &link).unwrap();
    assert!(allow(&link, both(Access::Open)).is_err());
    assert_eq!(mode(&target), 0o600);
    assert!(allow_inside(&link, both(Access::Open), &Meter::default()).is_err());
}

#[test]
fn an_acl_fixes_the_groups_choice_and_keeps_its_people_as_they_are() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("keys");
    file(&f, 0o640);
    for mask in [4, 0] {
        if !give_list(&f, 6, mask) {
            return;
        }
        let list = || crate::meta::get_bytes(&f, "system.posix_acl_access").unwrap();
        let before = list();
        assert!(allow(&f, both(Access::Change)).is_err());
        assert_eq!(list(), before, "the mask {mask} stays");
        allow(&f, others(Access::Open)).unwrap();
        assert_eq!(mode(&f), 0o604 | u32::from(mask) << 3);
        allow(&f, others(Access::None)).unwrap();
        assert_eq!(list(), before);
        let rights = Rights::read(&f).unwrap();
        assert_eq!(rights.choices().unwrap().enabled(), [false, true]);
    }
}

#[test]
fn an_acl_shows_what_the_group_can_do_and_not_its_mask() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("keys");
    file(&f, 0o640);
    for (mask, group) in [(6, Open), (4, Open), (2, No), (0, No)] {
        if !give_list(&f, 6, mask) {
            return;
        }
        let rights = Rights::read(&f).unwrap();
        let choices = rights.choices().unwrap();
        let want = [Shown::Is(group), Shown::Is(No)];
        assert_eq!(choices.shown(None), want, "mask {mask}");
        assert_eq!(choices.shown(Some(true)), want, "mask {mask}, read-only");
        assert_eq!(
            choices.notes().first().map(|(line, _)| line.as_str()),
            Some("This item has rules for single people or groups.")
        );
    }
}

#[test]
fn a_link_among_the_items_greys_the_choices() {
    let t = tempfile::tempdir().unwrap();
    let (target, link) = (t.path().join("target"), t.path().join("link"));
    file(&target, 0o600);
    symlink(&target, &link).unwrap();
    let read = [&target, &link].map(|p| Rights::read(p));
    let [target, link] = read.each_ref().map(Option::as_ref);
    for both in [[target, link], [link, target]] {
        let rights = Rights::shared(both).unwrap();
        let choices = rights.choices().unwrap();
        assert_eq!(choices.enabled(), [false; 2]);
        let notes = choices.notes();
        assert_eq!(notes[0].0, "A link among them has no permissions of its own.");
    }
    assert_eq!(Rights::shared([link]).unwrap().choices(), None);
}

#[test]
fn hidden_items_of_the_home_folder_get_nothing_and_lose_what_everything_loses() {
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join(name);
    for dir in ["data", "data/me", "data/me/.ssh", "data/me/Music"] {
        folder(&at(dir), 0o700);
    }
    let hidden = ["data/me/.ssh", "data/me/.ssh/key", "data/me/.netrc"];
    let shown = ["data/me/Music/song", "data/me/Music/.cover"];
    for f in [&hidden[1..], &shown[..]].concat() {
        file(&at(f), 0o600);
    }
    // The account's entry may name the home folder by a link.
    symlink(at("data/me"), at("home")).unwrap();
    let change = |top: &str, change| {
        let picked = pick(&at(top), change).at_home(&at("home"));
        super::allow_inside(&at(top), &picked, true, &Meter::default()).unwrap()
    };
    let line = "Hidden items directly in your home folder stay as they are; only those in other folders change.";
    let modes = |of: &[&str]| -> Vec<u32> { of.iter().map(|f| mode(&at(f))).collect() };

    for top in ["data", "data/me"] {
        let done = change(top, both(Access::Open));
        assert_eq!(modes(&hidden), [0o700, 0o600, 0o600], "from {top}");
        assert_eq!(modes(&shown), [0o644; 2], "from {top}");
        let (_, text) = kept_box(&done.kept).unwrap();
        assert_eq!(text, line);
        undone(&done.undo.unwrap());
        assert_eq!(modes(&shown), [0o600; 2]);
    }

    // Opened and chosen by itself.
    let done = change("data/me/.ssh", others(Access::Open));
    assert_eq!(done.kept, []);
    assert_eq!(modes(&hidden), [0o705, 0o604, 0o600]);

    let mixed = Change { group: Some(Access::Open), others: Some(Access::None) };
    assert_eq!(change("data/me", mixed).kept.len(), 2);
    assert_eq!(modes(&hidden), [0o705, 0o604, 0o600]);
    assert_eq!(change("data/me", both(Access::None)).kept, []);
    assert_eq!(modes(&hidden), [0o700, 0o600, 0o600]);
}

#[test]
fn what_snaps_keep_and_what_hidden_links_of_the_home_folder_lead_to_stays_too() {
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join("me").join(name);
    let folders = ["", "snap", "dotfiles", "dotfiles/ssh", "Work", "Work/snap"];
    folders.iter().for_each(|dir| folder(&at(dir), 0o700));
    let stay = ["snap/profile", "dotfiles/ssh", "dotfiles/ssh/key", "dotfiles/vimrc"];
    let go = ["dotfiles/notes", "Work/snap/plan", "Work/linked"];
    for f in [&stay[..1], &stay[2..], &go[..]].concat() {
        file(&at(f), 0o600);
    }
    for (link, to) in [
        (".ssh", "dotfiles/ssh"),
        (".vimrc", "dotfiles/vimrc"),
        (".gone", "nowhere"),
        ("shown", "Work/linked"),
        ("Work/.hidden", "linked"),
    ] {
        symlink(to, at(link)).unwrap();
    }
    let change = |top: &str, change| {
        let picked = pick(&at(top), change).at_home(&at(""));
        super::allow_inside(&at(top), &picked, true, &Meter::default()).unwrap()
    };
    let modes = |of: &[&str]| -> Vec<u32> { of.iter().map(|f| mode(&at(f))).collect() };

    let done = change("", others(Access::Open));
    assert_eq!(modes(&stay), [0o600, 0o700, 0o600, 0o600]);
    assert_eq!(mode(&at("snap")), 0o700);
    assert_eq!(modes(&go), [0o604; 3]);
    let named: Vec<_> =
        (names(&done.kept).into_iter()).filter(|(_, why)| **why != Kept::Hidden).collect();
    let want = [
        ("me/dotfiles/ssh", &Kept::LinkedAtHome),
        ("me/dotfiles/vimrc", &Kept::LinkedAtHome),
        ("me/snap", &Kept::Programs),
    ];
    assert_eq!(named, want);

    // Chosen by itself.
    assert_eq!(change("dotfiles/ssh", others(Access::Open)).kept, []);
    assert_eq!(modes(&stay), [0o600, 0o705, 0o604, 0o600]);
    file(&at("snap/profile"), 0o604);
    assert_eq!(change("", both(Access::None)).kept, []);
    assert_eq!(modes(&stay), [0o600, 0o700, 0o600, 0o600]);
}

#[test]
fn a_link_target_saved_while_the_question_about_undo_is_up_stays_closed() {
    let home = PathBuf::from(std::env::var_os("HOME").expect("the test session's"));
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join(name);
    folder(&at("dot"), 0o700);
    file(&at("dot/rc"), 0o600);
    let link = home.join(".saved-meanwhile");
    symlink(at("dot/rc"), &link).unwrap();
    let picked = Picked { stays: Arc::default(), ..pick(&at("dot"), others(Access::Open)) };
    let room = Some(Room::of(0));
    let mut job =
        RemoveJob::start(vec![Removal::Allow { path: at("dot"), picked, room }], None, || {});
    let mut asked = None;
    reprisebus::testbus::until("the job asks", || {
        asked = job.poll().into_iter().find_map(|ev| match ev {
            RemoveEvent::Done { removed: Removed::TooMuchToUndo(picked), .. } => Some(picked),
            _ => None,
        });
        asked.is_some()
    });
    let picked = asked.expect("asked");
    file(&at("new"), 0o600);
    std::fs::rename(at("new"), at("dot/rc")).unwrap();
    let done = super::allow_inside(&at("dot"), &picked, false, &Meter::default()).unwrap();
    std::fs::remove_file(&link).unwrap();
    assert_eq!(names(&done.kept), [("dot/rc", &Kept::LinkedAtHome)]);
    assert_eq!(mode(&at("dot/rc")), 0o600);
}

#[test]
fn a_second_name_and_a_link_in_a_hidden_folder_open_nothing_hidden() {
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join("me").join(name);
    for dir in ["", ".ssh", ".config", "backup", "dot", "dot/nvim", "Docs"] {
        folder(&at(dir), 0o700);
    }
    let files = [".ssh/key", ".token", "dot/nvim/init", "dot/plain", "Docs/a"];
    files.iter().for_each(|f| file(&at(f), 0o600));
    std::fs::hard_link(at(".ssh/key"), at("backup/key")).unwrap();
    std::fs::hard_link(at(".token"), at("Docs/token")).unwrap();
    symlink("../dot/nvim", at(".config/nvim")).unwrap();
    let change = |top: &str, change| {
        let picked = pick(&at(top), change).at_home(&at(""));
        super::allow_inside(&at(top), &picked, true, &Meter::default()).unwrap()
    };
    let modes = || files.map(|f| mode(&at(f)));

    let done = change("", others(Access::Open));
    assert_eq!(modes(), [0o600, 0o600, 0o600, 0o604, 0o604]);
    assert_eq!(mode(&at("dot/nvim")), 0o700);
    let named: Vec<_> =
        (names(&done.kept).into_iter()).filter(|(_, why)| **why != Kept::Hidden).collect();
    let want = [
        ("me/Docs/token", &Kept::LinkedMaybeHidden),
        ("me/backup/key", &Kept::LinkedMaybeHidden),
        ("me/dot/nvim", &Kept::LinkedAtHome),
    ];
    assert_eq!(named, want);

    // Files of the home folder among several chosen.
    std::fs::hard_link(at(".token"), at("again")).unwrap();
    file(&at("own"), 0o600);
    let picked = pick(&at("again"), others(Access::Open)).at_home(&at(""));
    assert_eq!(picked.leaves(&at("again")), Some(Kept::LinkedMaybeHidden));
    assert_eq!(picked.leaves(&at("own")), None);
    assert_eq!(picked.leaves(&at("Docs/token")), None, "chosen in Docs");
    std::fs::remove_file(at("again")).unwrap();

    // One folder of several chosen, then by itself.
    let mut picked = pick(&at("Docs"), others(Access::Open));
    picked.items = Arc::new(
        [at("Docs"), at("backup")].map(|f| as_read(&std::fs::metadata(f).unwrap())).into(),
    );
    let picked = picked.at_home(&at(""));
    let done = super::allow_inside(&at("Docs"), &picked, true, &Meter::default()).unwrap();
    assert_eq!(names(&done.kept), [("Docs/token", &Kept::LinkedMaybeHidden)]);
    assert_eq!(mode(&at(".token")), 0o600);
    assert_eq!(change("Docs", others(Access::Open)).kept, []);
    assert_eq!(modes(), [0o600, 0o604, 0o600, 0o604, 0o604]);
    assert_eq!(change("", both(Access::None)).kept, []);
    assert_eq!(modes(), [0o600; 5]);
}

#[test]
fn a_hidden_link_into_a_dead_mount_is_passed_over() {
    if !reprisebus::testsession::alone_with_mounts() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("me");
    for dir in ["", "nas", "keys"] {
        folder(&home.join(dir), 0o700);
    }
    for (link, to) in [(".docs", "nas/docs"), (".ssh", "keys")] {
        symlink(to, home.join(link)).unwrap();
    }
    let keys = id_of(&home.join("keys")).unwrap();
    let _mount = reprisebus::testsession::StoppedMount::over(&home.join("nas"));
    let stays = crate::testfs::within(move || Stays::of([home].into_iter()));
    assert_eq!(stays.targets, [keys].into());
}

#[test]
fn the_home_folders_page_says_what_becomes_of_its_hidden_items() {
    let home = Choices { home: true, ..choices(&[(DIR | 0o700, 0)]) };
    let stay = "Hidden items directly in your home folder get no new rights; only those in other folders do.";
    let open = "Others can then open Documents, Pictures and hidden items too, if only this folder kept them closed.";
    let new = "With the box ticked, what is made later in the folders inside gets the same rights.";
    let closing = [Change::default(), both(Access::None)];
    for change in closing {
        assert_eq!(home.home(change), Some(vec![stay.into()]));
    }
    let group = Change { group: Some(Access::Change), others: Some(Access::None) };
    for change in [others(Access::Open), group] {
        // The umask would not give the group's.
        let also = (change == group).then_some(new);
        let want = [Some(stay), Some(open), also].into_iter().flatten();
        let want = Some(want.map(String::from).collect());
        assert_eq!(home.home(change), want);
        let one = choices(&[(DIR | 0o700, 0)]);
        assert_eq!(one.home(change), None);
        assert_eq!(one.with(&home).home(change), want);
    }
    assert!(!home.home_may_pass());
    let strict = Choices { umask: 0o077, ..home.clone() };
    assert!(strict.home_may_pass());
    let want = [stay, open, new].map(String::from).to_vec();
    assert_eq!(strict.home(others(Access::Open)), Some(want));
    assert_eq!(strict.home(Change::default()), Some(vec![stay.into()]));
    assert_eq!(home.offered(), [Access::None, Access::Open]);
    assert_eq!(choices(&[(DIR | 0o700, 0)]).offered(), Access::ALL);
    let given = [(DIR | 0o707, 0), (DIR | 0o555, 0o020)]
        .map(|one| Choices { home: true, ..choices(&[one]) });
    assert!(given.iter().all(|c| c.offered() == Access::ALL), "as it is");
    assert_eq!(home.beside_a_link().home(group), None);
}

#[test]
fn an_item_that_took_the_name_since_the_page_read_it_is_left_alone() {
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join(name);
    let another = |e: io::Error| assert_eq!(e.to_string(), "another item has this name now");
    file(&at("plan"), 0o600);
    file(&at("diary"), 0o600);
    let picked = pick(&at("plan"), both(Access::Open));
    std::fs::rename(at("plan"), at("old")).unwrap();
    std::fs::rename(at("diary"), at("plan")).unwrap();
    another(allow_picked(&at("plan"), &picked).unwrap_err());
    let moves = AttrMoves {
        read_only: Some(true),
        allow: Some(Picked { inside: false, ..picked.clone() }),
        ..Default::default()
    };
    let w = crate::props::write_set(vec![at("plan")], None, moves, None, false);
    assert_eq!((w.failed.len(), w.allowed.len()), (1, 0));
    assert_eq!(mode(&at("plan")), 0o600, "nor does it get Read-only");
    std::fs::remove_file(at("plan")).unwrap();
    symlink(at("old"), at("plan")).unwrap();
    another(allow_picked(&at("plan"), &picked).unwrap_err());
    allow_picked(&at("old"), &picked).unwrap();
    assert_eq!(mode(&at("old")), 0o644);

    folder(&at("top"), 0o700);
    folder(&at("private"), 0o700);
    file(&at("private/key"), 0o600);
    let picked = pick(&at("top"), both(Access::Open));
    std::fs::remove_dir(at("top")).unwrap();
    std::fs::rename(at("private"), at("top")).unwrap();
    another(super::allow_inside(&at("top"), &picked, true, &Meter::default()).unwrap_err());
    assert_eq!([mode(&at("top")), mode(&at("top/key"))], [0o700, 0o600]);
}

#[test]
fn an_item_made_anew_on_the_number_of_the_one_the_page_read_gets_no_choice() {
    let t = tempfile::tempdir().unwrap();
    file(&t.path().join("plan"), 0o600);
    folder(&t.path().join("top"), 0o700);
    for name in ["plan", "top"] {
        let path = t.path().join(name);
        let was = mode(&path);
        let mut picked = pick(&path, both(Access::Open));
        make_anew(&path);
        // ext4 gives the number again by itself.
        let (_, mut it) = Arc::get_mut(&mut picked.items).unwrap().drain().next().unwrap();
        it.read.file = crate::undo::file_id(&path).unwrap();
        picked.items = Arc::new([(it.read.file, it)].into());
        let refused = allow_picked(&path, &picked).unwrap_err();
        assert_eq!(refused.to_string(), "another item has this name now", "{name}");
        assert_eq!(mode(&path), was, "{name}");
    }
}

#[test]
fn a_copy_that_an_overlay_makes_of_an_item_as_it_is_written_is_still_that_item() {
    if !reprisebus::testsession::alone_with_mounts() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    // The temp folder of a container is an overlay, which cannot be the upper one of another.
    crate::testfs::sh(&format!("mount -t tmpfs none {}", t.path().display()));
    let at = |name: &str| t.path().join(name);
    for dir in ["low", "up", "work", "low/Docs", "low/Docs/stick", "low/Pics"] {
        folder(&at(dir), 0o700);
    }
    file(&at("low/plan"), 0o400);
    file(&at("low/Docs/in"), 0o600);
    let born = |name: &str| std::fs::metadata(at("low").join(name)).unwrap().created().unwrap();
    let lower = ["plan", "Docs", "Pics"].map(born);
    crate::testfs::mount_overlay(&at("low"), &at("up"), &at("work"));
    crate::testfs::mount_tmpfs(&at("low/Docs/stick"));
    chmod(&at("low/Docs/stick"), 0o700);
    let picked = |name: &str, inside| {
        let rights = Rights::read(&at("low").join(name)).unwrap();
        rights.choices().unwrap().picked(both(Access::Open), inside)
    };
    let write = |name: &str, moves: AttrMoves, tree| {
        let w = crate::props::write_set(vec![at("low").join(name)], None, moves, None, tree);
        assert!(w.failed.is_empty(), "{name}: {:?}", w.failed);
        w
    };
    let m = Meter::default();
    // The write bit goes on before the choice, on the lower file.
    let moves = |picked: &Picked| AttrMoves { allow: Some(picked.clone()), ..Default::default() };
    let plan = picked("plan", false);
    write("plan", AttrMoves { read_only: Some(false), ..moves(&plan) }, false);
    for (name, tree) in [("Docs", true), ("Pics", false)] {
        let choice = picked(name, true);
        let w = write(name, AttrMoves { index: Some(false), ..moves(&choice) }, tree);
        assert_eq!(w.inside.len(), usize::from(tree), "{name}");
        for inside in &w.inside {
            let failed = inside.write(&m).failed;
            assert!(failed.is_none(), "{name}: {failed:?}");
        }
        let done = super::allow_inside(&w.whole[0], &choice, true, &m).unwrap();
        let other = [(PathBuf::from("Docs/stick"), Kept::OtherDrive)];
        assert_eq!(done.kept, if tree { &other[..] } else { &[] }, "{name}");
    }
    let modes = ["plan", "Docs", "Docs/in", "Docs/stick", "Pics"];
    let modes = modes.map(|name| mode(&at("low").join(name)));
    assert_eq!(modes, [0o644, 0o755, 0o644, 0o700, 0o755]);
    let copies = ["plan", "Docs", "Pics"].map(born);
    assert!(lower.iter().zip(copies).all(|(was, now)| *was < now));
}

#[test]
fn clearing_read_only_gives_nothing_back_that_a_choice_took() {
    let t = tempfile::tempdir().unwrap();
    let group = |access| Change { group: Some(access), others: None };
    let f = t.path().join("top/plan");
    folder(&t.path().join("top"), 0o755);
    for (was, changes, after) in [
        (0o664, &[group(Open)][..], 0o644),
        (0o664, &[group(No)], 0o604),
        (0o664, &[group(Edit)], 0o664),
        (0o666, &[others(No)], 0o660),
        (0o666, &[others(Open)], 0o664),
        // The same mode again as Read-only left, which the older note was good for.
        (0o664, &[group(No), group(Open)], 0o644),
    ] {
        let _ = std::fs::remove_file(&f);
        file(&f, was);
        set_read_only(&f, true).unwrap();
        for change in changes {
            allow_inside(&t.path().join("top"), *change, &Meter::default()).unwrap();
        }
        assert_eq!(mode(&f) & 0o222, 0, "still read-only");
        set_read_only(&f, false).unwrap();
        assert_eq!(mode(&f), after, "{was:o} {changes:?}");
    }

    file(&f, 0o664);
    set_read_only(&f, true).unwrap();
    let done = allow_inside(&t.path().join("top"), group(No), &Meter::default()).unwrap();
    undone(&done.undo.unwrap());
    assert_eq!(mode(&f), 0o444);
    set_read_only(&f, false).unwrap();
    assert_eq!(mode(&f), 0o644, "Undo brings no write bit back");
}

#[test]
fn a_folder_whose_listing_breaks_off_is_named_and_nothing_in_it_changes() {
    let t = tempfile::tempdir().unwrap();
    let top = t.path().join("top");
    folder(&top, 0o755);
    for d in ["broken", "sound"] {
        folder(&top.join(d), 0o755);
        file(&top.join(d).join("a"), 0o644);
        file(&top.join(d).join("b"), 0o644);
    }
    let broken = std::fs::metadata(top.join("broken")).unwrap().ino();
    crate::ops::BREAKS_OFF.set(Some(broken));
    let done = allow_inside(&top, both(Access::None), &Meter::default());
    crate::ops::BREAKS_OFF.set(None);
    let kept = done.unwrap().kept;
    assert!(
        matches!(&kept[..], [(rel, Kept::Failed(_))] if rel == Path::new("top/broken")),
        "{kept:?}"
    );
    let modes = ["broken/a", "broken/b", "sound/a", "sound/b"].map(|f| mode(&top.join(f)));
    assert_eq!(modes, [0o644, 0o644, 0o600, 0o600]);
}

#[test]
fn a_deep_tree_changes_to_the_bottom_and_back_to_the_top() {
    let t = tempfile::tempdir().unwrap();
    let top = t.path().join("top");
    let mut dirs = vec![top.clone()];
    for _ in 0..2 * OPEN_LEVELS + 3 {
        dirs.push(dirs[dirs.len() - 1].join("d"));
    }
    std::fs::create_dir_all(&dirs[dirs.len() - 1]).unwrap();
    for dir in &dirs {
        // Listed in either order, one of them comes after the folder beside it.
        file(&dir.join("a"), 0o600);
        file(&dir.join("z"), 0o600);
        chmod(dir, 0o700);
    }
    let all = |dir_mode, file_mode| {
        dirs.iter().all(|d| {
            let files = ["a", "z"].map(|f| mode(&d.join(f)));
            mode(d) == dir_mode && files == [file_mode; 2]
        })
    };
    let picked = pick(&top, both(Access::Open));
    let room = Room::of(1 << 20);
    room.count(&top, &picked, &Meter::default());
    assert!(all(0o700, 0o600), "counting writes nothing");
    let done = allow_inside(&top, picked.change, &Meter::default()).unwrap();
    assert!(done.kept.is_empty(), "{:?}", done.kept);
    assert!(all(0o755, 0o644));
    let Some(Undoable::Allowed { items, .. }) = &done.undo else {
        panic!("an undo");
    };
    let bytes: u64 = items.iter().map(crate::undo::moded_bytes).sum();
    assert_eq!(room.taken.load(Ordering::Relaxed), bytes);
    assert!(room.is_enough());
    let less = Room { most: bytes - 1, ..room };
    assert!(!less.is_enough());
    undone(&done.undo.unwrap());
    assert!(all(0o700, 0o600));
}

#[test]
fn everything_inside_changes_but_for_what_is_not_the_folders_and_undo_gives_it_back() {
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join(name);
    file(&at("outside"), 0o600);
    folder(&at("top"), 0o700);
    folder(&at("top/in"), 0o750);
    folder(&at("top/shared"), 0o770);
    file(&at("top/a"), 0o600);
    file(&at("top/in/run"), 0o700);
    file(&at("top/in/locked"), 0o400);
    std::fs::hard_link(at("outside"), at("top/shared/planted")).unwrap();
    std::fs::hard_link(at("top/a"), at("top/in/twin")).unwrap();
    symlink(at("outside"), at("top/link")).unwrap();
    let _door = std::os::unix::net::UnixListener::bind(at("top/door")).unwrap();
    chmod(&at("top/door"), 0o700);

    let modes = |want: [(&str, u32); 8]| {
        let now = want.map(|(name, _)| (name, mode(&at(name))));
        let shown = |all: [(&str, u32); 8]| all.map(|(n, m)| format!("{n} {m:o}"));
        assert_eq!(shown(now), shown(want));
    };
    let before = [
        ("outside", 0o600),
        ("top", 0o700),
        ("top/in", 0o750),
        ("top/shared", 0o770),
        ("top/a", 0o600),
        ("top/in/run", 0o700),
        ("top/in/locked", 0o400),
        ("top/door", 0o700),
    ];
    let given = [
        ("outside", 0o600),
        ("top", 0o707),
        ("top/in", 0o757),
        ("top/shared", 0o777),
        ("top/a", 0o606),
        ("top/in/run", 0o707),
        ("top/in/locked", 0o404),
        ("top/door", 0o700),
    ];
    let meter = Meter::default();
    let done = allow_inside(&at("top"), others(Access::Change), &meter).unwrap();
    modes(given);
    assert_eq!(names(&done.kept), [("top/shared/planted", &Kept::Linked)]);
    let hidden = [".ssh", ".netrc"].map(|name| (name.into(), Kept::Hidden));
    let (title, text) = kept_box(&[done.kept, hidden.into()].concat()).unwrap();
    assert_eq!(title, "Some Items Keep Their Permissions");
    let both = "Hidden items directly in your home folder stay as they are; only those in other folders change.\n\n1 item was not changed";
    assert!(text.starts_with(both), "{}", text.text);
    assert_eq!(kept_box(&[]), None);

    let undo = done.undo.unwrap();
    let redo = undone(&undo);
    modes(before);
    assert!(redo.unmerged.is_empty());
    let redone = undone(&redo.inverses[0]);
    modes(given);

    chmod(&at("top/in/run"), 0o705);
    let out = undone(&redone.inverses[0]);
    assert_eq!(out.unmerged.len(), 1);
    assert_eq!(mode(&at("top/in/run")), 0o705);
    assert_eq!(mode(&at("top/a")), 0o600);
}

#[test]
fn a_folder_opens_after_its_contents_and_closes_before_them() {
    let t = tempfile::tempdir().unwrap();
    let top = t.path().join("top");
    folder(&top, 0o700);
    file(&top.join("a"), 0o600);
    let order = |change| {
        let done = allow_inside(&top, change, &Meter::default()).unwrap();
        let Some(Undoable::Allowed { items, .. }) = done.undo else {
            panic!("an undo");
        };
        let rels = items.iter().map(|i| i.rel.to_string_lossy().into_owned());
        rels.collect::<Vec<_>>()
    };
    assert_eq!(order(both(Access::Open)), ["a", ""]);
    assert_eq!(order(both(Access::None)), ["", "a"]);
}

#[test]
fn a_cancel_leaves_the_rest_and_its_undo_covers_what_was_written() {
    let t = tempfile::tempdir().unwrap();
    let top = t.path().join("top");
    folder(&top, 0o755);
    file(&top.join("a"), 0o644);
    let meter = Meter::default();
    meter.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let done = allow_inside(&top, both(Access::None), &meter).unwrap();
    assert_eq!((mode(&top), mode(&top.join("a"))), (0o700, 0o644));
    undone(&done.undo.unwrap());
    assert_eq!(mode(&top), 0o755);
}

#[test]
fn an_undo_leaves_another_item_that_took_the_name_and_goes_through_no_link() {
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join(name);
    folder(&at("top"), 0o700);
    folder(&at("top/in"), 0o700);
    file(&at("top/in/a"), 0o600);
    file(&at("top/b"), 0o600);
    file(&at("top/c"), 0o600);
    let done = allow_inside(&at("top"), others(Access::Open), &Meter::default()).unwrap();
    std::fs::rename(at("top/c"), at("c")).unwrap();
    std::fs::rename(at("top/in"), at("moved")).unwrap();
    symlink(at("moved"), at("top/in")).unwrap();
    std::fs::rename(at("top/b"), at("b")).unwrap();
    file(&at("top/b"), 0o604);
    let out = undone(&done.undo.unwrap());
    let [told] = &out.unmerged[..] else {
        panic!("{:?}", out.unmerged);
    };
    assert!(told.contains("top/c: It is no longer there"), "{}", told.text);
    assert_eq!(mode(&at("top")), 0o700);
    assert_eq!(mode(&at("moved/a")), 0o604);
    assert_eq!((mode(&at("b")), mode(&at("top/b"))), (0o604, 0o604));
}

/// Another file or folder in the place of the one at `path`, of its mode and with a later birth.
fn make_anew(path: &Path) {
    let born = || std::fs::metadata(path).unwrap().created().unwrap();
    let (old, was) = (born(), mode(path));
    while born() <= old {
        match path.is_dir() {
            true => std::fs::remove_dir(path).map(|()| folder(path, was)).unwrap(),
            false => std::fs::remove_file(path).map(|()| file(path, was)).unwrap(),
        }
    }
}

#[test]
fn an_undo_tells_an_item_made_anew_on_the_old_ones_number_by_its_birth() {
    for (name, births) in [("a", true), ("in", true), ("a", false)] {
        let t = tempfile::tempdir().unwrap();
        let at = |name: &str| t.path().join(name);
        folder(&at("in"), 0o755);
        file(&at("a"), 0o644);
        let path = at(name);
        let before = Before::read(&path).unwrap();
        allow(&path, others(Access::None)).unwrap();
        let (mut undo, closed) = (before.undo(&path).unwrap(), mode(&path));
        make_anew(&path);
        let Undoable::Allowed { items, .. } = &mut undo else { panic!("{undo:?}") };
        let it = &mut Arc::get_mut(items).unwrap()[0];
        // ext4 gives the number again by itself.
        it.id.file = crate::undo::file_id(&path).unwrap();
        if !births {
            it.id = it.id.file.into();
        }
        let undone = undo.reverse(None, &[], false, Since::Copied, &mut Default::default());
        assert_eq!((undone.is_err(), mode(&path) == closed), (births, births), "{name} {births}");
    }
}

#[test]
fn an_undo_leaves_rights_that_changed_while_the_rest_of_the_set_was_written() {
    use crate::testfs::dead;
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join(name);
    let paths = ["a", "b"].map(at);
    paths.iter().for_each(|p| file(p, 0o600));
    let read = paths.each_ref().map(|p| as_read(&std::fs::symlink_metadata(p).unwrap()));
    let picked = Picked {
        inside: false,
        items: Arc::new(read.into()),
        ..pick(&paths[0], others(Access::Open))
    };
    let moves = AttrMoves { allow: Some(picked), ..Default::default() };
    let written = at(".a");
    let another = dead::during("rename", &at(".b"), move || chmod(&written, 0o640));
    let w = crate::props::write_set(paths.to_vec(), None, moves, Some(true), false);
    another.join().unwrap();
    let undone = |undo: &Undoable| {
        let _ = undo.reverse(None, &[], false, Since::Copied, &mut Default::default());
    };
    w.allowed.iter().for_each(undone);
    assert_eq!([".a", ".b"].map(|name| mode(&at(name))), [0o640, 0o600]);
}

#[test]
fn a_choice_made_with_read_only_keeps_what_the_choice_did_not_move() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("plan");
    file(&f, 0o666);
    let moves = |read_only, change| AttrMoves {
        read_only,
        allow: Some(pick(&f, change)),
        ..Default::default()
    };
    let locked = moves(Some(true), others(Access::Open));
    let before = locked.before(&f).unwrap();
    write_item(&f, &locked, None).unwrap();
    assert_eq!(mode(&f), 0o444);
    let undo = before.undo(&f).unwrap();
    if crate::meta::get(&f, "user.reprise.read-only").is_ok_and(|n| n.is_some()) {
        write_item(&f, &moves(Some(false), others(Access::None)), None).unwrap();
        assert_eq!(mode(&f), 0o660, "the group writes again");
        chmod(&f, 0o444);
    }
    undone(&undo);
    assert_eq!(mode(&f), 0o666);
}

#[test]
fn the_innermost_closed_folder_above_is_named_and_an_open_one_is_not() {
    let t = tempfile::tempdir().unwrap();
    let (home, open) = (t.path().join("home"), t.path().join("home/open"));
    let inside = open.join("plan");
    std::fs::create_dir_all(&open).unwrap();
    std::fs::write(&inside, "x").unwrap();
    let gid = std::fs::metadata(&open).unwrap().gid();
    let closed = |gid| closed_above(&inside, gid);
    // The temp folder itself is closed: it goes by its own name.
    let top = t.path().file_name().unwrap().to_string_lossy().into_owned();
    let named = |name: &str, out| (name.to_string(), out);
    chmod(&home, 0o755);
    chmod(&open, 0o755);
    chmod(t.path(), 0o700);
    assert_eq!(closed(gid), [named(&top, Out::Both)]);
    chmod(&home, 0o700);
    assert_eq!(closed(gid), [named("home", Out::Both)]);
    chmod(t.path(), 0o755);
    if !closed_above(t.path(), gid).is_empty() {
        return;
    }
    chmod(&home, 0o750);
    assert_eq!(closed(gid), [named("home", Out::Others)]);
    chmod(&open, 0o705);
    let each = [named("open", Out::Group), named("home", Out::Others)];
    assert_eq!(closed(gid), each);
    let own = [named("home", Out::AllButItsGroup)];
    assert_eq!(closed(gid + 1), own, "the group comes in as everyone else, where that is open");
    chmod(t.path(), 0o700);
    assert_eq!(closed(gid + 1), [named(&top, Out::Both)]);
    chmod(t.path(), 0o755);
    chmod(&open, 0o755);
    chmod(&home, 0o755);
    assert_eq!(closed(gid), []);
}

fn passed(group: u8, others: u8) -> Option<Passed> {
    Some(Passed { group, others })
}

fn passes_on(p: &Path) -> bool {
    let can = ForNew::read(p) != ForNew::NoDrive;
    if !can {
        eprintln!("SKIPPED: no default ACLs");
    }
    can
}

#[test]
fn only_what_the_umask_would_not_give_is_passed_on() {
    let change = |group, others| Change { group, others };
    for (picked, mode, now, umask, want) in [
        (change(None, Some(Edit)), 0o757, None, 0o022, passed(5, 7)),
        (change(Some(Edit), None), 0o770, None, 0o077, passed(7, 0)),
        // The folder lets its group change it, but nobody picked that.
        (change(None, Some(Edit)), 0o777, None, 0o022, passed(5, 7)),
        (change(None, Some(Open)), 0o775, None, 0o022, None),
        (change(None, Some(Open)), 0o755, None, 0o022, None),
        (change(None, Some(Open)), 0o705, None, 0o077, passed(0, 5)),
        // A folder its owner can't change.
        (change(None, Some(Edit)), 0o555, None, 0o022, None),
        (change(None, Some(Open)), 0o755, passed(5, 7), 0o022, None),
        (change(None, Some(No)), 0o750, passed(5, 7), 0o022, None),
        (change(None, Some(No)), 0o770, passed(7, 7), 0o022, passed(7, 0)),
        // New items closed to everyone else by hand stay so.
        (change(Some(Edit), None), 0o775, passed(5, 0), 0o022, passed(7, 0)),
        (change(Some(Open), None), 0o755, passed(5, 0), 0o022, passed(5, 0)),
    ] {
        let got = picked.passes(DIR | mode, now, umask);
        assert_eq!(got, want, "{picked:?} {mode:o} {now:?} {umask:o}");
    }
}

#[test]
fn what_is_made_in_a_folder_gets_its_choice_until_that_is_taken_back() {
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join(name);
    folder(&at("flat"), 0o755);
    file(&at("letter"), 0o640);
    if !passes_on(&at("flat")) {
        return;
    }
    let before = Before::read(&at("flat")).unwrap();
    allow(&at("flat"), others(Access::Change)).unwrap();
    let undo = before.undo(&at("flat")).expect("an Undo");

    std::fs::write(at("flat/list"), "milk").unwrap();
    crate::ops::write_document(&at("flat/saved"), None, None, b"eggs").unwrap();
    std::fs::create_dir_all(at("flat/in/deep")).unwrap();
    std::fs::write(at("flat/in/deep/list"), "tea").unwrap();
    for f in ["flat/list", "flat/saved", "flat/in/deep/list"] {
        assert_eq!(mode(&at(f)) & 0o007, 0o006, "{f}");
        assert_eq!(own_list(&at(f)).unwrap(), None, "{f} has a mode alone");
    }
    assert_eq!(mode(&at("flat/in/deep")) & 0o007, 0o007);
    // Saved again, by a new file in its place.
    let there = crate::ops::stat_there(&at("flat/list")).unwrap();
    crate::ops::write_document(&at("flat/list"), there.as_ref(), None, b"milk, bread").unwrap();
    assert_eq!(mode(&at("flat/list")) & 0o007, 0o006);

    std::fs::rename(at("letter"), at("flat/letter")).unwrap();
    assert_eq!(mode(&at("flat/letter")), 0o640, "moved in");
    use std::os::unix::fs::OpenOptionsExt;
    let mut private = std::fs::File::options();
    let private = private.write(true).create_new(true).mode(0o600);
    private.open(at("flat/key")).unwrap();
    assert_eq!(mode(&at("flat/key")), 0o600, "its maker closed it");

    let copied = |to: &str| {
        crate::ops::copy_xattrs(&at("flat"), &std::fs::File::open(at(to)).unwrap());
        ForNew::read(&at(to))
    };
    folder(&at("copy"), 0o755);
    assert_eq!(copied("copy"), ForNew::Umask, "the choice was made for the folder");

    allow(&at("flat"), others(Access::Open)).unwrap();
    assert_eq!(ForNew::read(&at("flat")), ForNew::Umask);
    std::fs::write(at("flat/later"), "").unwrap();
    assert_eq!(mode(&at("flat/later")), 0o666 & !crate::ops::umask());
    assert_eq!(ForNew::read(&at("flat/in")).passed(), passed(5, 7));
    allow_inside(&at("flat"), others(Access::Open), &Meter::default()).unwrap();
    for f in ["flat/in", "flat/in/deep"] {
        assert_eq!(ForNew::read(&at(f)), ForNew::Umask, "{f}");
        assert_eq!(mode(&at(f)) & 0o007, 0o005, "{f}");
    }
    assert_eq!(mode(&at("flat/in/deep/list")) & 0o007, 0o004);

    allow(&at("flat"), others(Access::Change)).unwrap();
    undone(&undo);
    assert_eq!(mode(&at("flat")), 0o755);
    assert_eq!(ForNew::read(&at("flat")), ForNew::Umask);
}

#[test]
fn everything_inside_passes_the_choice_on_and_undo_and_redo_carry_it() {
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join(name);
    for dir in ["top", "top/in", "top/own"] {
        folder(&at(dir), 0o700);
    }
    if !passes_on(&at("top")) {
        return;
    }
    let of = |dir: &str| ForNew::read(&at(dir));
    // Rules for an owner who may not even write are nobody's choice here.
    let own = |rights: u16| {
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, rights) in [(0x01u16, rights), (0x04, 0), (0x20, 0)] {
            acl.extend(tag.to_le_bytes());
            acl.extend(rights.to_le_bytes());
            acl.extend(u32::MAX.to_le_bytes());
        }
        acl
    };
    let path = at::c_path(&at("top/own")).unwrap();
    let (name, value) = (c"system.posix_acl_default", own(5));
    // SAFETY: both names are NUL-terminated and `value` is readable for its length.
    let rc = unsafe {
        let value = (value.as_ptr().cast(), value.len());
        libc::setxattr(path.as_ptr(), name.as_ptr(), value.0, value.1, 0)
    };
    assert_eq!(rc, 0);
    assert_eq!(of("top/own"), ForNew::OwnRules);

    let done = allow_inside(&at("top"), others(Access::Change), &Meter::default()).unwrap();
    assert_eq!(names(&done.kept), [("top/own", &Kept::OwnRulesForNew)]);
    assert_eq!(mode(&at("top/own")), 0o707, "the choice itself goes to it");
    let all = ["top", "top/in"].map(of);
    assert_eq!(all, [ForNew::Passed(Passed { group: 5, others: 7 }); 2]);

    let redo = undone(&done.undo.expect("an Undo"));
    assert_eq!(["top", "top/in"].map(of), [ForNew::Umask; 2]);
    assert_eq!(mode(&at("top/in")), 0o700);
    assert_eq!(of("top/own"), ForNew::OwnRules);
    undone(&redo.inverses[0]);
    assert_eq!(["top", "top/in"].map(of), all);

    let done = allow_inside(&at("top"), others(Access::None), &Meter::default()).unwrap();
    passing::write(&at("top/in"), passed(0, 5)).unwrap();
    undone(&done.undo.expect("an Undo"));
    assert_eq!(of("top/in").passed(), passed(0, 5));
    assert_eq!(mode(&at("top/in")), 0o700);
}

#[test]
fn the_home_folder_passes_nothing_on_and_the_folders_in_it_do() {
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join(name);
    for dir in ["me", "me/Music", "me/.ssh"] {
        folder(&at(dir), 0o700);
    }
    if !passes_on(&at("me")) {
        return;
    }
    let mut picked = pick(&at("me"), others(Access::Open)).at_home(&at("me"));
    picked.umask = 0o077;
    allow_picked(&at("me"), &picked).unwrap();
    assert_eq!(ForNew::read(&at("me")), ForNew::Umask);
    super::allow_inside(&at("me"), &picked, true, &Meter::default()).unwrap();
    let all = ["me", "me/Music", "me/.ssh"].map(|dir| ForNew::read(&at(dir)).passed());
    assert_eq!(all, [None, passed(0, 5), None]);
}

#[test]
fn the_page_says_what_becomes_of_new_items() {
    let of = |mode: u32, for_new: ForNew| {
        let mut one = choices(&[(DIR | mode, 0)]);
        one.items[0].for_new = for_new;
        one
    };
    let says = |c: &Choices, change: Change| c.new_items(change, None);
    let ours = ForNew::Passed(Passed { group: 5, others: 7 });
    let (pass, end) = (tr!("rights-new-passed"), tr!("rights-new-end"));
    let (drive, own) = (tr!("rights-new-drive"), tr!("rights-new-own-rules"));
    let (more, not_yet) = (tr!("rights-new-more"), tr!("rights-new-not-yet"));
    let nothing = Change::default();
    let group = |access| Change { group: Some(access), ..Default::default() };
    for (mode, for_new, change, want) in [
        (0o755, ForNew::Umask, nothing, String::new()),
        (0o755, ForNew::Umask, others(Access::Open), String::new()),
        (0o755, ForNew::Umask, others(Access::Change), pass.clone()),
        (0o757, ours, nothing, pass),
        (0o757, ours, others(Access::Open), end.clone()),
        (0o757, ours, others(Access::None), end),
        (0o757, ForNew::Umask, nothing, tr!("rights-new-not-yet")),
        (0o755, ForNew::NoDrive, nothing, String::new()),
        (0o755, ForNew::NoDrive, others(Access::Change), drive),
        (0o755, ForNew::OwnRules, nothing, own),
        // Copied into a shared folder, which gave it the ACL and the copy its own mode.
        (0o755, ours, nothing, more.clone()),
        (0o755, ours, group(Access::Open), more),
        (0o755, ours, others(Access::Open), tr!("rights-new-end")),
        // The group changes the folder, and nobody picked that for new items.
        (0o775, ForNew::Umask, others(Access::Change), not_yet.clone()),
        (0o777, ours, nothing, not_yet),
        (0o777, ours, group(Access::Change), tr!("rights-new-passed")),
        // The folder keeps everyone else out.
        (0o750, ForNew::Umask, group(Access::Change), tr!("rights-new-passed")),
    ] {
        let page = of(mode, for_new);
        assert_eq!(says(&page, change), Some(want), "{mode:o} {for_new:?} {change:?}");
    }
    let home = Choices { home: true, ..of(0o700, ForNew::Umask) };
    assert_eq!(says(&home, others(Access::Open)), None);
    assert_eq!(says(&choices(&[(FILE | 0o644, 0)]), others(Access::Change)), None);

    let open = of(0o757, ForNew::Umask);
    assert!(open.renews(1, Access::Change), "picked again, it passes on");
    assert!(!of(0o757, ours).renews(1, Access::Change));
    assert!(of(0o755, ours).renews(1, Access::Open), "or ends");
    assert!(of(0o777, ours).renews(0, Access::Change));
    assert!(!of(0o757, ForNew::NoDrive).renews(1, Access::Change));
}

#[test]
fn a_copy_of_a_folder_keeps_what_closes_new_items_and_not_what_opens_them() {
    let given = |group, others| Passed { group, others };
    for (from, umask, want) in [
        (given(5, 7), 0o022, None),
        (given(7, 7), 0o002, None),
        (given(5, 0), 0o022, Some(given(5, 0))),
        (given(7, 0), 0o022, Some(given(5, 0))),
        (given(5, 0), 0o077, None),
    ] {
        let t = tempfile::tempdir().unwrap();
        folder(&t.path().join("d"), 0o755);
        if !passes_on(t.path()) {
            return;
        }
        passing::write(&t.path().join("d"), Some(from)).unwrap();
        let acl = crate::meta::get_bytes(&t.path().join("d"), "system.posix_acl_default");
        let copy = passing::for_a_copy(acl.unwrap().unwrap(), umask);
        assert_eq!(copy, want.map(Passed::bytes), "{from:?} {umask:o}");
    }
    let own = [2u32.to_le_bytes().to_vec(), vec![0; 8]].concat();
    assert_eq!(passing::for_a_copy(own.clone(), 0o022), Some(own), "not a choice's");
}
