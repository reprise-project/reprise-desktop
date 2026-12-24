//! An item's own permissions in words, for its Properties: what its mode and ACL say. They make no
//! claim about who can reach it, as a folder above or an administrator can change that.

use reprisekit::tr;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

mod change;
mod passing;
pub use change::{
    Access, Allowed, Before, Change, Choices, Kept, Moded, Picked, Room, Shown, allow, kept_box,
};
pub(crate) use change::{allow_inside, take_back};
#[cfg(test)]
pub(crate) use passing::Passed;
pub(crate) use passing::{Stand, for_a_copy};

const READ: u8 = 4;
const WRITE: u8 = 2;
const EXEC: u8 = 1;

/// The lines of the group and of everyone else.
const CHOICES: std::ops::Range<usize> = 1..3;

/// Entries of an ACL's named accounts and groups shown before the rest are counted.
const NAMED: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Account {
    User(u32),
    Group(u32),
}

/// The names read so far, each with its kept bytes as [`Rights::owner`] has them; an account without
/// one shows its number.
pub type Names = HashMap<Account, (String, usize)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Who {
    Owner,
    Everyone,
    Named(Account),
}

/// The owner and the permissions of an item, or those several items share: None where they differ.
/// Without lines, the items are links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rights {
    owner: Option<u32>,
    lines: Option<Vec<(Who, String)>>,
    /// None for links alone.
    choices: Option<Choices>,
    /// The drive keeps no modes, or an item's could not be told from the others'.
    unkept: bool,
}

impl Rights {
    /// Those of the item at `path`: of a link its owner alone, as it has no permissions of its own.
    /// None when they cannot be read; on a drive that makes them up, a line that says so.
    pub fn read(path: &Path) -> Option<Rights> {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(path).ok()?;
        if meta.is_symlink() {
            // The drive is asked about the link's folder: by the link, it is the target's drive.
            return keeps_modes(path.parent()?).then(|| Rights {
                owner: Some(meta.uid()),
                lines: Some(Vec::new()),
                choices: None,
                unkept: false,
            });
        }
        if !keeps_modes(path) {
            return Some(Rights {
                owner: None,
                lines: None,
                choices: None,
                unkept: true,
            });
        }
        let acl = own_list(path).ok()?;
        let rights = Rights::new((meta.uid(), meta.gid()), meta.mode(), acl.as_deref())?;
        Some(Rights {
            choices: Some(Choices::read(path, &meta, acl.as_deref())),
            ..rights
        })
    }

    /// Whether the drive keeps permissions to show.
    pub fn kept(&self) -> bool {
        !self.unkept
    }

    pub fn choices(&self) -> Option<&Choices> {
        self.choices.as_ref()
    }

    /// Those of `mode` with `acl`, as [`own_list`] read it.
    fn new((uid, gid): (u32, u32), mode: u32, acl: Option<&[u8]>) -> Option<Rights> {
        const USER: u16 = 0x02;
        const GROUP: u16 = 0x08;
        let bits = |shift: u32| (mode >> shift & 7) as u8;
        // With an ACL the mode's group bits are its mask, and the kernel skips an ACL whose mask
        // is empty.
        let mask = bits(3);
        let mut group = mask;
        let mut named = Vec::new();
        if let Some(acl) = acl.filter(|_| mask != 0) {
            for (tag, rights, id) in entries(acl)? {
                let given = rights & mask;
                match tag {
                    USER => named.push((Account::User(id), given)),
                    GROUP => named.push((Account::Group(id), given)),
                    GROUP_OBJ => group = given,
                    _ => {}
                }
            }
        }
        let is_dir = mode & libc::S_IFMT == libc::S_IFDIR;
        // In a sticky folder, only an item's or the folder's owner deletes it.
        let sticky = mode & libc::S_ISVTX != 0;
        let words = |rights: u8, own: bool| match is_dir {
            true => folder_words(rights, own),
            false => file_words(rights),
        };
        let mut lines = vec![
            (Who::Owner, words(bits(6), false)),
            (Who::Named(Account::Group(gid)), words(group, sticky)),
            (Who::Everyone, words(bits(0), sticky)),
        ];
        lines.extend((named.into_iter()).map(|(a, r)| (Who::Named(a), words(r, sticky))));
        Some(Rights {
            owner: Some(uid),
            lines: Some(lines),
            choices: None,
            unkept: false,
        })
    }

    /// Those `items` share; None when one of them has none to show. Links have no say in the
    /// permissions.
    pub fn shared<'a>(items: impl IntoIterator<Item = Option<&'a Rights>>) -> Option<Rights> {
        let mut items = items.into_iter();
        let first = items.next()??.clone();
        items.try_fold(first, |all, one| {
            let one = one?;
            if all.unkept || one.unkept {
                return Some(Rights {
                    unkept: true,
                    ..all
                });
            }
            let lines = match (all.lines, &one.lines) {
                (Some(l), one) if l.is_empty() => one.clone(),
                (Some(l), Some(one)) if one.is_empty() || l == *one => Some(l),
                _ => None,
            };
            Some(Rights {
                owner: all.owner.filter(|_| all.owner == one.owner),
                lines,
                choices: match (all.choices, one.choices.clone()) {
                    (Some(all), Some(one)) => Some(all.with(&one)),
                    (all, one) => all.or(one).map(Choices::beside_a_link),
                },
                unkept: false,
            })
        })
    }

    /// The accounts the rows name.
    pub fn accounts(&self) -> Vec<Account> {
        let lines = self.lines.iter().flatten().take(3 + NAMED);
        let mut accounts: Vec<Account> = self.owner.map(Account::User).into_iter().collect();
        accounts.extend(self.choices.as_ref().and_then(Choices::group));
        for (who, _) in lines {
            if let Who::Named(a) = who
                && !accounts.contains(a)
            {
                accounts.push(*a);
            }
        }
        accounts
    }

    /// The owner, and how many bytes at the end stay whole when a long name is cut.
    pub fn owner(&self, names: &Names) -> (String, usize) {
        let Some(uid) = self.owner else {
            return (tr!("rights-differ"), 0);
        };
        let name = shown(Account::User(uid), names);
        // SAFETY: geteuid has no preconditions.
        match uid == unsafe { libc::geteuid() } {
            true => kept_after(&name, tr!("rights-you", name = name.0.as_str())),
            false => name,
        }
    }

    /// Each line, with its kept bytes as [`Rights::owner`] has them. With [`Rights::choices`], the
    /// lines at [`CHOICES`] are those choices' labels.
    pub fn lines(&self, names: &Names) -> Vec<(String, usize)> {
        if self.unkept {
            return vec![(tr!("rights-drive"), 0)];
        }
        let labels = (self.choices.as_ref()).map(|c| c.labels(names));
        let Some(all) = &self.lines else {
            let differ = (tr!("rights-differ"), 0);
            return [differ]
                .into_iter()
                .chain(labels.into_iter().flatten())
                .collect();
        };
        let line = |(who, rights): &(Who, String)| {
            let rights = rights.as_str();
            let (name, line) = match who {
                Who::Owner => return (tr!("rights-owner", rights = rights), 0),
                Who::Everyone => return (tr!("rights-everyone-else", rights = rights), 0),
                Who::Named(a) => {
                    let name = shown(*a, names);
                    let line = match a {
                        Account::User(_) => {
                            tr!("rights-user", name = name.0.as_str(), rights = rights)
                        }
                        Account::Group(_) => {
                            tr!("rights-group", name = name.0.as_str(), rights = rights)
                        }
                    };
                    (name, line)
                }
            };
            kept_after(&name, line)
        };
        let mut lines: Vec<_> = all.iter().take(3 + NAMED).map(line).collect();
        if let (Some(labels), Some(rows)) = (labels, lines.get_mut(CHOICES)) {
            rows.clone_from_slice(&labels);
        }
        if let Some(more) = all.len().checked_sub(3 + NAMED).filter(|n| *n > 0) {
            lines.push((tr!("rights-more", count = more), 0));
        }
        lines
    }
}

const GROUP_OBJ: u16 = 0x04;

/// The entries of `acl`, the kernel's `system.posix_acl_access` attribute: a `u32` version, 2, then
/// for each entry its tag, rights and id, all little endian.
fn entries(acl: &[u8]) -> Option<impl Iterator<Item = (u16, u8, u32)>> {
    let (entries, rest) = acl.strip_prefix(&2u32.to_le_bytes())?.as_chunks::<8>();
    rest.is_empty().then(|| {
        entries.iter().map(|e| {
            let id = u32::from_le_bytes([e[4], e[5], e[6], e[7]]);
            (u16::from_le_bytes([e[0], e[1]]), e[2], id)
        })
    })
}

/// What `acl` gives the item's own group before its mask.
fn group_entry(acl: &[u8]) -> Option<u8> {
    let group = entries(acl)?.find(|(tag, ..)| *tag == GROUP_OBJ);
    group.map(|(_, rights, _)| rights)
}

/// The ACL of `path`, None without one: the mode says it all.
fn own_list(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match crate::meta::get_bytes(path, "system.posix_acl_access") {
        Err(e) if e.raw_os_error() == Some(libc::EOPNOTSUPP) => Ok(None),
        acl => acl,
    }
}

/// Whether `folder` is a folder itself, no link, that `uid` owns and nobody else can write. The
/// group may only where it is the user's private one and no ACL stands behind its bits.
pub(crate) fn only_ours(folder: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(meta) = std::fs::symlink_metadata(folder) else {
        return false;
    };
    let alone = || match meta.mode() & 0o022 {
        0 => true,
        0o020 => {
            crate::sysinfo::is_private_group(uid, meta.gid())
                && matches!(own_list(folder), Ok(None))
        }
        _ => false,
    };
    meta.is_dir() && meta.uid() == uid && alone()
}

fn shown(account: Account, names: &Names) -> (String, usize) {
    let (Account::User(id) | Account::Group(id)) = account;
    names
        .get(&account)
        .cloned()
        .unwrap_or_else(|| (id.to_string(), 0))
}

/// `line` and its kept bytes: those after `name` in it, and `name`'s own.
fn kept_after((name, keep): &(String, usize), line: String) -> (String, usize) {
    let end = (line.find(name)).map_or(line.len(), |at| at + name.len() - keep);
    let keep = line.len() - end;
    (line, keep)
}

type Name = Option<(String, usize)>;

/// The lookups that have not answered, each with those who wait for it.
struct Lookups(Mutex<Option<HashMap<Account, Vec<Sender<Name>>>>>);

impl Lookups {
    /// The answer to come of `lookup`, on a thread of its own, or of the one still out for
    /// `account`: a server that hangs holds one thread an account.
    fn ask(&'static self, account: Account, lookup: fn(Account) -> Name) -> Receiver<Name> {
        let (tx, rx) = channel();
        let mut out = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let out = out.get_or_insert_default();
        if let Some(waiting) = out.get_mut(&account) {
            waiting.push(tx);
            return rx;
        }
        let answer = move || {
            let name = lookup(account);
            let mut out = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let waiting = out.as_mut().and_then(|out| out.remove(&account));
            for tx in waiting.unwrap_or_default() {
                let _ = tx.send(name.clone());
            }
        };
        match std::thread::Builder::new()
            .name("account-name".into())
            .spawn(answer)
        {
            Ok(_) => _ = out.insert(account, vec![tx]),
            Err(e) => log::warn!("reprisefs: cannot start a thread for a name: {e}"),
        }
        rx
    }
}

/// The name of `account`: a user's full name with the login behind it, or the login alone where it
/// has no other name. The login is kept when the name is cut, as anyone may pick a full name that
/// reads as another account's. None without a name, once `closed`, and when the accounts' database,
/// which may be on a server, does not answer `within` that time.
pub fn name_within(account: Account, within: Duration, closed: &AtomicBool) -> Name {
    static LOOKUPS: Lookups = Lookups(Mutex::new(None));
    if closed.load(Ordering::Relaxed) {
        return None;
    }
    let name = LOOKUPS.ask(account, |account| match account {
        Account::User(uid) => crate::sysinfo::account(uid).map(user_name),
        Account::Group(gid) => crate::sysinfo::group_name(gid).map(|name| (name, 0)),
    });
    wait(&name, within, closed)
}

fn user_name((login, name): (String, String)) -> (String, usize) {
    match name == login {
        true => (login, 0),
        false => {
            let line = tr!("rights-account", name = name.as_str(), login = login);
            kept_after(&(name, 0), line)
        }
    }
}

fn wait(name: &Receiver<Name>, within: Duration, closed: &AtomicBool) -> Name {
    const SLICE: Duration = Duration::from_millis(50);
    let until = Instant::now() + within;
    while !closed.load(Ordering::Relaxed) && Instant::now() < until {
        match name.recv_timeout(SLICE) {
            Err(RecvTimeoutError::Timeout) => {}
            answer => return answer.ok().flatten(),
        }
    }
    None
}

fn file_words(rights: u8) -> String {
    match (rights & READ != 0, rights & WRITE != 0, rights & EXEC != 0) {
        (false, false, false) => tr!("rights-none"),
        (true, false, false) => tr!("rights-open"),
        (true, true, false) => tr!("rights-open-change"),
        (true, false, true) => tr!("rights-open-run"),
        (true, true, true) => tr!("rights-open-change-run"),
        (false, true, false) => tr!("rights-change"),
        (false, false, true) => tr!("rights-run"),
        (false, true, true) => tr!("rights-change-run"),
    }
}

/// `own`: in a folder that lets each delete only what is theirs.
fn folder_words(rights: u8, own: bool) -> String {
    match (rights & READ != 0, rights & WRITE != 0, rights & EXEC != 0) {
        // Writing to a folder takes the right to enter it.
        (false, _, false) => tr!("rights-none"),
        (true, _, false) => tr!("rights-folder-names"),
        (false, false, true) => tr!("rights-folder-known"),
        (true, false, true) => tr!("rights-open"),
        (true, true, true) if own => tr!("rights-folder-all-own"),
        (true, true, true) => tr!("rights-folder-all"),
        (false, true, true) if own => tr!("rights-folder-unseen-own"),
        (false, true, true) => tr!("rights-folder-unseen"),
    }
}

/// Whether the file system holding `path` keeps the modes of its files ([`modes_kept`]).
fn keeps_modes(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `c` is NUL-terminated and `fs` points at room for a statfs.
    if unsafe { libc::statfs(c.as_ptr(), fs.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: statfs returned 0, so it filled `fs`.
    modes_kept(unsafe { fs.assume_init() }.f_type)
}

/// `statfs` types of what a server, a host computer or a program (FUSE) keeps: modes and owner
/// numbers are the other side's or made up.
pub(crate) const REMOTE: [u32; 16] = [
    0x6969,      // NFS
    0x517b,      // SMB
    0xff53_4d42, // CIFS
    0xfe53_4d42, // SMB2
    0x0102_1997, // 9p
    0x5346_414f, // AFS (OpenAFS)
    0x6b41_4653, // AFS (kAFS)
    0x00c3_6400, // Ceph
    0x564c,      // NCP
    0x7375_7245, // Coda
    0x0bd0_0bd0, // Lustre
    0x1983_0326, // BeeGFS
    0x2003_0528, // OrangeFS
    0x786f_4256, // VirtualBox shared folders
    0xbacb_acbc, // VMware shared folders
    0x6573_5546, // FUSE, virtiofs
];

/// Whether file systems of `statfs` type `kind` keep modes. [`REMOTE`] ones, a disc's, a Mac's, and
/// FAT, exFAT and NTFS make them up.
fn modes_kept(kind: libc::__fsword_t) -> bool {
    const MADE_UP: [u32; 4] = [
        0x9660,      // ISO 9660
        0x1501_3346, // UDF
        0x4244,      // HFS
        0x482b,      // HFS+
    ];
    let made_up = REMOTE.iter().chain(&MADE_UP).any(|&k| k == kind as u32);
    !crate::props::FIXED_MODES.contains(&kind) && !made_up
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: u32 = libc::S_IFREG;
    const DIR: u32 = libc::S_IFDIR;

    /// An ACL of `(tag, rights, id)`.
    fn acl(entries: &[(u16, u8, u32)]) -> Vec<u8> {
        let mut out = 2u32.to_le_bytes().to_vec();
        for (tag, rights, id) in entries {
            out.extend(tag.to_le_bytes());
            out.extend(u16::from(*rights).to_le_bytes());
            out.extend(id.to_le_bytes());
        }
        out
    }

    fn lines(mode: u32, acl: Option<&[u8]>) -> Vec<String> {
        let names = Names::from([
            (Account::Group(100), ("users".to_string(), 0)),
            (Account::User(7), ("anna".to_string(), 0)),
        ]);
        let rights = Rights::new((0, 100), mode, acl).expect("the rights");
        rights.lines(&names).into_iter().map(|(l, _)| l).collect()
    }

    #[test]
    fn each_mode_says_what_its_bits_allow() {
        for (rights, file, folder, own) in [
            (0, "no access", "no access", "no access"),
            (1, "run, but not open", "open items known by name", ""),
            (2, "change, but not open", "no access", "no access"),
            (
                3,
                "change and run, but not open",
                "add and delete, see no names",
                "add, delete own, see no names",
            ),
            (4, "open", "see item names", ""),
            (5, "open and run", "open", ""),
            (6, "open and change", "see item names", ""),
            (
                7,
                "open, change and run",
                "open, add and delete items",
                "open, add, delete own items",
            ),
        ] {
            let own = if own.is_empty() { folder } else { own };
            let said = |owner: &str, others: &str| {
                [
                    format!("Owner: {owner}"),
                    format!("Group users: {others}"),
                    format!("Everyone else: {others}"),
                ]
            };
            let mode = rights << 6 | rights << 3 | rights;
            assert_eq!(lines(FILE | mode, None), said(file, file), "{rights}");
            assert_eq!(lines(DIR | mode, None), said(folder, folder), "{rights}");
            let sticky = DIR | libc::S_ISVTX | mode;
            assert_eq!(lines(sticky, None), said(folder, own), "{rights}");
        }
    }

    #[test]
    fn an_acls_accounts_follow_under_its_mask_and_the_rest_are_counted() {
        let entries = [
            (0x01, 6, u32::MAX),
            (0x02, 7, 7),
            (0x02, 2, 8),
            (0x04, 6, u32::MAX),
            (0x08, 4, 100),
            (0x08, 6, 101),
            (0x08, 6, 102),
            (0x10, 4, u32::MAX),
            (0x20, 0, u32::MAX),
        ];
        let whole = acl(&entries);
        let want = [
            "Owner: open and change",
            "Group users: open",
            "Everyone else: no access",
            "User anna: open",
            "User 8: no access",
            "Group users: open",
            "and 2 more entries",
        ];
        assert_eq!(lines(FILE | 0o640, Some(&whole)), want);
        let six = acl(&[&entries[..6], &entries[7..]].concat());
        let last = lines(FILE | 0o640, Some(&six)).pop();
        assert_eq!(last.as_deref(), Some("and 1 more entry"));
        // The kernel goes by the mode alone here.
        assert_eq!(lines(FILE | 0o604, Some(&whole)).len(), 3);
        assert_eq!(Rights::new((0, 0), FILE, Some(b"")), Some(plain(FILE)));
        assert_eq!(Rights::new((0, 0), FILE | 0o70, Some(b"?")), None);
    }

    fn plain(mode: u32) -> Rights {
        Rights::new((0, 0), mode, None).expect("the rights")
    }

    #[test]
    fn several_items_show_what_they_share() {
        let names = Names::new();
        let mine = Rights::new((7, 0), FILE | 0o600, None);
        let (a, b) = (Some(plain(FILE | 0o600)), Some(plain(FILE | 0o644)));
        let shared = |items: [&Option<Rights>; 2]| Rights::shared(items.map(Option::as_ref));
        let differ = "Differs between the items".to_string();

        let modes = shared([&a, &b]).expect("both have rights");
        assert_eq!(modes.owner(&names), a.as_ref().unwrap().owner(&names));
        assert_eq!(modes.lines(&names), [(differ.clone(), 0)]);
        assert_eq!(modes.accounts(), [Account::User(0)]);
        let owners = shared([&a, &mine]).expect("both have rights");
        assert_eq!(owners.owner(&names), (differ, 0));
        assert_eq!(owners.lines(&names), a.as_ref().unwrap().lines(&names));
        assert_eq!(shared([&a, &a]), a);
        assert_eq!(shared([&a, &None]), None);
        assert_eq!(shared([&None, &a]), None);
    }

    #[test]
    fn a_drive_that_makes_its_modes_up_has_no_rights_to_show() {
        let dir = tempfile::tempdir().expect("a temp dir");
        assert!(Rights::read(dir.path()).is_some());
        assert!(modes_kept(0xef53));
        for made_up in [
            0x4d44,
            0x2011_bab0,
            0x7366_746e,
            0x6969,
            0xff53_4d42,
            0x6573_5546,
        ] {
            assert!(!modes_kept(made_up), "{made_up:#x}");
        }
    }

    #[test]
    fn a_link_shows_its_owner_and_leaves_the_permissions_to_the_others() {
        use std::os::unix::fs::{MetadataExt, symlink};
        let dir = tempfile::tempdir().expect("a temp dir");
        let at = |name: &str| dir.path().join(name);
        symlink("/", at("root")).expect("a link");
        symlink("gone", at("broken")).expect("a link");
        std::fs::write(at("file"), "hello").expect("write");
        let me = std::fs::metadata(at("file")).expect("the file").uid();
        let [root, broken, file] = ["root", "broken", "file"].map(|n| Rights::read(&at(n)));
        for link in [&root, &broken] {
            let link = link.as_ref().expect("a link has an owner");
            assert_eq!(link.accounts(), [Account::User(me)]);
            assert_eq!(link.lines(&Names::new()), []);
        }
        for items in [[&root, &file, &broken], [&file, &broken, &root]] {
            let shared = Rights::shared(items.map(Option::as_ref)).expect("they share a drive");
            let file = file.as_ref().expect("the file has rights");
            assert_eq!((shared.owner, &shared.lines), (file.owner, &file.lines));
        }
        assert_eq!(Rights::shared([root.as_ref(), broken.as_ref()]), root);
    }

    #[test]
    fn a_name_that_does_not_come_is_asked_for_once_and_not_waited_for_past_the_sheet() {
        use std::sync::atomic::AtomicUsize;
        static LOOKUPS: Lookups = Lookups(Mutex::new(None));
        static HUNG: Mutex<()> = Mutex::new(());
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        const LONG: Duration = Duration::from_secs(60);
        fn lookup(_: Account) -> Name {
            ASKED.fetch_add(1, Ordering::Relaxed);
            drop(HUNG.lock());
            Some(("anna".into(), 0))
        }
        let hung = HUNG.lock().expect("the server hangs");
        let [first, second] = [(); 2].map(|()| LOOKUPS.ask(Account::User(7), lookup));
        let start = Instant::now();
        assert_eq!(wait(&first, LONG, &AtomicBool::new(true)), None);
        assert_eq!(wait(&first, Duration::ZERO, &AtomicBool::new(false)), None);
        assert!(start.elapsed() < LONG);
        drop(hung);
        for name in [first, second] {
            let name = wait(&name, LONG, &AtomicBool::new(false));
            assert_eq!(name, Some(("anna".into(), 0)));
        }
        assert_eq!(ASKED.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn an_account_shows_its_full_name_with_its_user_name_behind_it() {
        let name = |login: &str, name: &str| user_name((login.into(), name.into())).0;
        assert_eq!(name("joe", "Grandpa Joe"), "Grandpa Joe (joe)");
        assert_eq!(name("joe", "joe"), "joe");
    }

    #[test]
    fn a_long_full_name_is_cut_before_the_user_name_behind_it() {
        // SAFETY: geteuid has no preconditions.
        let me = unsafe { libc::geteuid() };
        let full = format!("root (root) {}", "a".repeat(200));
        let named = |id| (Account::User(id), user_name(("eve".into(), full.clone())));
        let names = Names::from([named(me), named(me + 1)]);
        let entries = [(0x02, 6, me + 1), (0x04, 4, u32::MAX), (0x10, 6, u32::MAX)];
        let rights = |uid| Rights::new((uid, 100), FILE | 0o660, Some(&acl(&entries))).unwrap();
        let kept = |(line, keep): (String, usize)| {
            let (cut, kept) = line.split_at(line.len() - keep);
            assert!(cut.ends_with(&full), "{line}");
            kept.to_string()
        };
        assert_eq!(kept(rights(me).owner(&names)), " (eve) (you)");
        assert_eq!(kept(rights(me + 1).owner(&names)), " (eve)");
        let user = rights(me).lines(&names).pop().expect("the ACL's account");
        assert_eq!(kept(user), " (eve): open and change");
    }
}
