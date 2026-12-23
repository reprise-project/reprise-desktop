use super::*;
use crate::props::{AttrMoves, set_read_only, write_item};
use crate::rights::Rights;
use crate::undo::Since;
use std::os::unix::fs::{PermissionsExt, symlink};

const FILE: u32 = libc::S_IFREG;
const DIR: u32 = libc::S_IFDIR;

fn others(access: Access) -> Change {
    Change {
        others: Some(access),
        ..Default::default()
    }
}

fn both(access: Access) -> Change {
    Change {
        group: Some(access),
        others: Some(access),
    }
}

/// `change` picked for the item now at `path`, and everything inside, outside of any home folder.
fn pick(path: &Path, change: Change) -> Picked {
    Picked {
        change,
        inside: true,
        items: Arc::new(crate::undo::file_id(path).into_iter().collect()),
        stays: Arc::new(Stays::default().into()),
    }
}

fn allow(path: &Path, change: Change) -> io::Result<()> {
    super::allow(path, &pick(path, change))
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

/// An ACL that gives account 12345 `named` under `mask`, and the group r; false, said, where the
/// drive has none.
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
    let rc = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            acl.as_ptr().cast(),
            acl.len(),
            0,
        )
    };
    if rc != 0 {
        eprintln!("SKIPPED: no ACLs ({})", io::Error::last_os_error());
    }
    rc == 0
}

fn undone(undo: &Undoable) -> crate::undo::Reversed {
    let mut out = Default::default();
    undo.reverse(None, false, Since::Copied, &mut out).unwrap();
    out
}

fn names(kept: &[(PathBuf, Kept)]) -> Vec<(&str, &Kept)> {
    let mut all: Vec<_> = kept.iter().map(|(p, k)| (p.to_str().unwrap(), k)).collect();
    all.sort_by_key(|(p, _)| *p);
    all
}

#[test]
fn each_choice_writes_its_bits_and_no_more_than_the_owner_has() {
    use Access::{Change as Edit, None as No, Open};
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
    let group = Change {
        group: Some(No),
        others: None,
    };
    assert_eq!(group.applied(FILE | 0o666), 0o606);
}

fn choices(modes: &[(u32, u32)]) -> Choices {
    let item = |&(mode, back): &(u32, u32)| Item {
        mode,
        back,
        group: 7,
    };
    Choices {
        items: modes.iter().map(item).collect(),
        ids: Arc::default(),
        group: Some(1),
        own_list: false,
        fixed: None,
        home: false,
        closed: Vec::new(),
    }
}

#[test]
fn a_choice_shows_the_mode_with_read_only_as_the_page_has_it() {
    use Access::{Change as Edit, None as No, Open};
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
            [
                Shown::Other("change, but not open".into()),
                Shown::Other("run, but not open".into()),
            ],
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
        assert_eq!(
            choices.notes(),
            [("Only the owner can change this.".into(), 0)]
        );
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
    use Access::{None as No, Open};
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
        assert_eq!(
            notes[0].0,
            "A link among them has no permissions of its own."
        );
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

    let mixed = Change {
        group: Some(Access::Open),
        others: Some(Access::None),
    };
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
    let stay = [
        "snap/profile",
        "dotfiles/ssh",
        "dotfiles/ssh/key",
        "dotfiles/vimrc",
    ];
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
    let named: Vec<_> = (names(&done.kept).into_iter())
        .filter(|(_, why)| **why != Kept::Hidden)
        .collect();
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
    let named: Vec<_> = (names(&done.kept).into_iter())
        .filter(|(_, why)| **why != Kept::Hidden)
        .collect();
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
        [at("Docs"), at("backup")]
            .map(|f| id_of(&f).unwrap())
            .into(),
    );
    let picked = picked.at_home(&at(""));
    let done = super::allow_inside(&at("Docs"), &picked, true, &Meter::default()).unwrap();
    assert_eq!(
        names(&done.kept),
        [("Docs/token", &Kept::LinkedMaybeHidden)]
    );
    assert_eq!(mode(&at(".token")), 0o600);
    assert_eq!(change("Docs", others(Access::Open)).kept, []);
    assert_eq!(modes(), [0o600, 0o604, 0o600, 0o604, 0o604]);
    assert_eq!(change("", both(Access::None)).kept, []);
    assert_eq!(modes(), [0o600; 5]);
}

#[test]
fn a_hidden_link_into_a_dead_mount_is_passed_over() {
    const INSIDE: &str = "REPRISE_RIGHTS_DEAD_MOUNT_TEST";
    if std::env::var_os(INSIDE).is_none() {
        crate::testfs::in_own_namespace(
            "rights::change::tests::a_hidden_link_into_a_dead_mount_is_passed_over",
            INSIDE,
        );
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
    let Some(_mount) = crate::testfs::StoppedMount::over(&home.join("nas")) else {
        return;
    };
    let stays = crate::testfs::within(move || Stays::of([home].into_iter()));
    assert_eq!(stays.targets, [keys].into());
}

#[test]
fn the_home_folders_page_says_what_becomes_of_its_hidden_items() {
    let home = Choices {
        home: true,
        ..choices(&[(DIR | 0o700, 0)])
    };
    let stay = "Hidden items directly in your home folder get no new rights; only those in other folders do.";
    let open = "Others can then also open hidden items inside that only this folder kept closed.";
    let closing = [Change::default(), both(Access::None)];
    for change in closing {
        assert_eq!(home.home(change), Some(vec![stay.into()]));
    }
    let group = Change {
        group: Some(Access::Change),
        others: Some(Access::None),
    };
    for change in [others(Access::Open), group] {
        let want = Some(vec![stay.into(), open.into()]);
        assert_eq!(home.home(change), want);
        let one = choices(&[(DIR | 0o700, 0)]);
        assert_eq!(one.home(change), None);
        assert_eq!(one.with(&home).home(change), want);
    }
    assert_eq!(home.offered(), [Access::None, Access::Open]);
    assert_eq!(choices(&[(DIR | 0o700, 0)]).offered(), Access::ALL);
    let given = [(DIR | 0o707, 0), (DIR | 0o555, 0o020)].map(|one| Choices {
        home: true,
        ..choices(&[one])
    });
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
    another(super::allow(&at("plan"), &picked).unwrap_err());
    let moves = AttrMoves {
        read_only: Some(true),
        allow: Some(Picked {
            inside: false,
            ..picked.clone()
        }),
        ..Default::default()
    };
    let w = crate::props::write_set(vec![at("plan")], moves, None, false);
    assert_eq!((w.failed.len(), w.allowed.len()), (1, 0));
    assert_eq!(mode(&at("plan")), 0o600, "nor does it get Read-only");
    std::fs::remove_file(at("plan")).unwrap();
    symlink(at("old"), at("plan")).unwrap();
    another(super::allow(&at("plan"), &picked).unwrap_err());
    super::allow(&at("old"), &picked).unwrap();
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
fn clearing_read_only_gives_nothing_back_that_a_choice_took() {
    use Access::{Change as Edit, None as No, Open};
    let t = tempfile::tempdir().unwrap();
    if let Err(e) = crate::meta::set(t.path(), "user.reprise.test", Some("1")) {
        eprintln!("SKIPPED: {} takes no user xattrs ({e})", t.path().display());
        return;
    }
    let group = |access| Change {
        group: Some(access),
        others: None,
    };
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
    let less = Room {
        most: bytes - 1,
        ..room
    };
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

    // One of them changed since keeps what it has.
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
    meter
        .cancel
        .store(true, std::sync::atomic::Ordering::Relaxed);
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
    assert!(
        told.contains("top/c: It is no longer there"),
        "{}",
        told.text
    );
    assert_eq!(mode(&at("top")), 0o700);
    assert_eq!(mode(&at("moved/a")), 0o604);
    assert_eq!((mode(&at("b")), mode(&at("top/b"))), (0o604, 0o604));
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
    write_item(&f, &locked, None, false).unwrap();
    assert_eq!(mode(&f), 0o444);
    let undo = before.undo(&f).unwrap();
    if crate::meta::get(&f, "user.reprise.read-only").is_ok_and(|n| n.is_some()) {
        write_item(&f, &moves(Some(false), others(Access::None)), None, false).unwrap();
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
    assert_eq!(
        closed(gid + 1),
        own,
        "the group comes in as everyone else, where that is open"
    );
    chmod(t.path(), 0o700);
    assert_eq!(closed(gid + 1), [named(&top, Out::Both)]);
    chmod(t.path(), 0o755);
    chmod(&open, 0o755);
    chmod(&home, 0o755);
    assert_eq!(closed(gid), []);
}
