//! Letting the group and everyone else open or change an item, for its Properties: what the page
//! offers ([`Choices`]), the change ([`Change`]) and its Undo.
//!
//! Each write goes to a descriptor whose owner, kind and mount were read from that descriptor, so a
//! name swapped in the meantime leads nowhere else.

use super::passing::{self, ForNew, Passed, Stand};
use super::{Account, Names, file_words, folder_words, shown};
use crate::listing::{LINK_WAIT, follow_links};
use crate::ops::{ByReason, LeftOut, Mount, OPEN_LEVELS, Reason, at, entries_at, on_a_line};
use crate::progress::Meter;
use crate::search::SNAP_DATA;
use crate::undo::{FileId, ItemId, Undoable};
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, OsStr};
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

pub(super) const MODE: u32 = 0o7777;

/// In a folder, Open lists and enters it and Change also adds and deletes items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    None,
    Open,
    Change,
}

impl Access {
    pub const ALL: [Access; 3] = [Access::None, Access::Open, Access::Change];

    pub fn text(self) -> String {
        match self {
            Access::None => tr!("rights-choice-none"),
            Access::Open => tr!("rights-choice-open"),
            Access::Change => tr!("rights-choice-change"),
        }
    }
}

/// The choices a person made; None leaves that part of the mode alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub group: Option<Access>,
    pub others: Option<Access>,
}

impl Change {
    pub fn is_empty(&self) -> bool {
        *self == Change::default()
    }

    /// `mode` with the change. Nobody gets to change or run what the owner can't, and a set-user or
    /// set-group program is run by no one who couldn't before, as it runs with its owner's or
    /// group's rights.
    fn applied(self, mode: u32) -> u32 {
        let is_dir = mode & libc::S_IFMT == libc::S_IFDIR;
        let sets_id = mode & (libc::S_ISUID | libc::S_ISGID) != 0;
        let mut new = mode & MODE;
        for (shift, access) in [(3, self.group), (0, self.others)] {
            let Some(access) = access else { continue };
            let run = match (is_dir, sets_id) {
                (true, _) => 1,
                (false, true) => mode >> shift & 1,
                (false, false) => mode >> 6 & 1,
            };
            let bits = match access {
                Access::None => 0,
                Access::Open => 4 | run,
                Access::Change => 4 | run | mode >> 6 & 2,
            };
            new = new & !(7 << shift) | bits << shift;
        }
        new
    }

    /// What a folder is to pass on: `mode` is the folder's with the change already in it, `now`
    /// what it passes on and `umask` what settles new items without that. A picked choice goes to
    /// new items as the folder has it, the other's keep what they get today. None where the umask
    /// gives as much.
    fn passes(self, mode: u32, now: Option<Passed>, umask: u32) -> Option<Passed> {
        let by_umask = Passed::by_umask(umask);
        let class = |access: Option<Access>, shift: u32, now: Option<u8>, by_umask: u8| {
            let own = (mode >> shift & 7) as u8;
            match (access, now) {
                (Some(_), _) => (own, own & !by_umask != 0),
                (None, Some(now)) => (now, now != by_umask),
                (None, None) => (by_umask, false),
            }
        };
        let (group, one) = class(self.group, 3, now.map(|p| p.group), by_umask.group);
        let (others, other) = class(self.others, 0, now.map(|p| p.others), by_umask.others);
        (one || other).then_some(Passed { group, others })
    }

    /// Whether it may let somebody do more than before: "Can open" does on a closed item.
    fn gives(self) -> bool {
        let gives = |a| matches!(a, Some(Access::Open | Access::Change));
        gives(self.group) || gives(self.others)
    }

    /// The write bits that clearing Read-only is not to give back after it.
    fn takes_back(self) -> u32 {
        let bit = |a, bit| match a {
            Some(Access::None | Access::Open) => bit,
            Some(Access::Change) | None => 0,
        };
        bit(self.group, 0o020) | bit(self.others, 0o002)
    }
}

/// The choices, and the items they were picked for: what took the name of one since gets nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked {
    pub change: Change,
    /// They are for everything inside a folder too: [`crate::removal::Removal::Allow`] writes them.
    pub inside: bool,
    items: Arc<HashMap<FileId, Known>>,
    /// Read when the first of them is written, for all of them.
    stays: Arc<OnceLock<Stays>>,
    umask: u32,
}

/// An item as the page read it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Known {
    read: ItemId,
    /// What a write of the OK made of it on an overlay: the copy, which has a birth of its own.
    copied: OnceLock<ItemId>,
}

impl Known {
    fn of(read: ItemId) -> (FileId, Known) {
        (read.file, Known { read, copied: OnceLock::new() })
    }

    fn is(&self, now: &ItemId) -> bool {
        [Some(&self.read), self.copied.get()].into_iter().flatten().any(|id| !id.born_apart(now))
    }
}

/// An item that the choices were picked for, held for as long as an OK writes to it: its drop
/// notes the copy that a write made of it ([`Known::copied`]).
pub struct Checked<'a> {
    picked: &'a Picked,
    held: Held,
}

impl Checked<'_> {
    /// Writes the choices to the item alone.
    pub fn allow(&mut self) -> io::Result<()> {
        self.held.look_again()?;
        match self.held.wanted(self.picked)? {
            (_, Some(kept)) => Err(io::Error::other(kept.why())),
            (wanted, None) => self.held.write(wanted),
        }
    }
}

impl Drop for Checked<'_> {
    fn drop(&mut self) {
        if self.held.look_again().is_ok()
            && let Some(known) = self.picked.items.get(&self.held.id())
            && !known.is(&self.held.item)
        {
            let _ = known.copied.set(self.held.item);
        }
    }
}

impl Picked {
    /// An error where the item at `path` is not one they were picked for.
    pub fn check(&self, path: &Path) -> io::Result<Checked<'_>> {
        Ok(Checked { picked: self, held: self.hold(path)? })
    }

    fn hold(&self, path: &Path) -> io::Result<Held> {
        let known = |held: &Held| self.items.get(&held.id()).is_some_and(|it| it.is(&held.item));
        match Held::top(path) {
            Ok(held) if known(&held) => Ok(held),
            Err(e) if e.raw_os_error() != Some(libc::ELOOP) => Err(e),
            _ => Err(io::Error::other(tr!("rights-another"))),
        }
    }

    /// These for a job that starts over: what stays is read again.
    pub(crate) fn afresh(&self) -> Picked {
        Picked { stays: Arc::default(), ..self.clone() }
    }

    /// Why they leave the item at `path` as it is, where it was not chosen by itself.
    pub(crate) fn leaves(&self, path: &Path) -> Option<Kept> {
        let (dir, name) = (id_of(path.parent()?)?, path.file_name()?);
        let stays = self.stays();
        (stays.named(dir, name.as_bytes())).or_else(|| {
            let own = std::fs::symlink_metadata(path).ok()?;
            let second = own.is_file() && own.nlink() > 1 && stays.homes.contains(&dir);
            (stays.linked((own.dev(), own.ino()))).or(second.then_some(Kept::LinkedMaybeHidden))
        })
    }

    fn stays(&self) -> &Stays {
        self.stays.get_or_init(|| match self.change.gives() {
            true => {
                let env = std::env::var_os("HOME").map(PathBuf::from);
                Stays::of(crate::sysinfo::home(euid()).into_iter().chain(env))
            }
            false => Stays::default(),
        })
    }

    /// These with `home` for the account's home folder.
    #[cfg(test)]
    pub(crate) fn at_home(mut self, home: &Path) -> Picked {
        let stays = match self.change.gives() {
            true => Stays::of([home.into()].into_iter()),
            false => Stays::default(),
        };
        self.stays = Arc::new(stays.into());
        self
    }
}

/// What a choice that lets somebody do more leaves as it is, with all in it.
#[derive(Debug, Default, PartialEq, Eq)]
struct Stays {
    /// The account's home folder, by its entry and by `$HOME`: the hidden items directly in it and
    /// its [`SNAP_DATA`] stay.
    homes: HashSet<FileId>,
    /// What the links among them, and directly in the folders among them, lead to.
    targets: HashSet<FileId>,
}

impl Stays {
    /// Those of the home folders `homes`, a link passed over when its target does not answer, and so
    /// a folder.
    fn of(homes: impl Iterator<Item = PathBuf>) -> Stays {
        let mut stays = Stays::default();
        let (mut links, mut folders) = (Vec::new(), Vec::new());
        for home in homes {
            let Some(id) = id_of(&home).filter(|id| stays.homes.insert(*id)) else {
                continue;
            };
            let items = std::fs::read_dir(home).into_iter().flatten().flatten();
            for it in items.filter(|it| stays.named(id, it.file_name().as_bytes()).is_some()) {
                match it.file_type() {
                    Ok(t) if t.is_symlink() => links.push(it.path()),
                    Ok(t) if t.is_dir() => folders.push(it.path()),
                    _ => {}
                }
            }
        }
        // As `.config/nvim` leads into a folder of someone's settings.
        let inside = follow_links(folders, links_in, LINK_WAIT, None);
        links.extend(inside.into_iter().flatten());
        let targets = follow_links(links, id_of, LINK_WAIT, None);
        stays.targets = targets.into_iter().flatten().collect();
        stays
    }

    /// Why the item `name` of the folder `dir` stays, by where it is.
    fn named(&self, dir: FileId, name: &[u8]) -> Option<Kept> {
        if !self.homes.contains(&dir) {
            return None;
        }
        match name.starts_with(b".") {
            true => Some(Kept::Hidden),
            false => (name == SNAP_DATA.as_bytes()).then_some(Kept::Programs),
        }
    }

    /// Why the item `id` stays, by what links to it.
    fn linked(&self, id: FileId) -> Option<Kept> {
        self.targets.contains(&id).then_some(Kept::LinkedAtHome)
    }
}

fn links_in(dir: &Path) -> Vec<PathBuf> {
    let items = std::fs::read_dir(dir).into_iter().flatten().flatten();
    items.filter(|it| it.file_type().is_ok_and(|t| t.is_symlink())).map(|it| it.path()).collect()
}

/// What `path` leads to, links followed.
fn id_of(path: &Path) -> Option<FileId> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.dev(), meta.ino()))
}

/// Why both choices are greyed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fixed {
    NotYours,
    ReadOnlyDrive,
    SetGroup,
    /// A link is among the items, and it has no permissions to choose.
    Link,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    Is(Access),
    /// Rights none of the choices stand for, in words.
    Other(String),
    Differs,
}

/// What an item lets people do, as the page read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Item {
    mode: u32,
    /// The write bits that clearing Read-only gives back.
    back: u32,
    /// What its ACL gives the group, under the mask the mode's group bits then are; all three bits
    /// without one.
    group: u32,
    for_new: ForNew,
}

impl Item {
    /// Its mode with Read-only at `read_only` where that moved, the group's bits those the group
    /// really has.
    fn with(self, read_only: Option<bool>) -> u32 {
        let mode = match read_only {
            Some(true) => self.mode & !0o222,
            Some(false) if self.mode & 0o200 == 0 => self.mode | 0o200 | self.back,
            _ => self.mode,
        };
        mode & (self.group << 3 | !0o070)
    }
}

/// Whom a closed folder above keeps out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Out {
    Both,
    /// Both but for the folder's own group, which is another than the item's.
    AllButItsGroup,
    Group,
    Others,
}

/// What the page's choices start from, for one item or several.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choices {
    items: Vec<Item>,
    ids: Arc<HashMap<FileId, Known>>,
    /// The group, where the items share it.
    group: Option<u32>,
    /// An ACL has rules for single people or groups, whose rights the mode's group bits limit.
    own_list: bool,
    fixed: Option<Fixed>,
    /// The home folder, or one above it, is among them.
    home: bool,
    /// The folders above that keep people out, by name.
    closed: Vec<(String, Out)>,
    umask: u32,
}

impl Choices {
    /// `meta` is no link's, and its drive keeps modes.
    pub(super) fn read(path: &Path, meta: &std::fs::Metadata, acl: Option<&[u8]>) -> Choices {
        let mode = meta.mode();
        let fixed = if meta.uid() != euid() {
            Some(Fixed::NotYours)
        } else if crate::props::Mount::by_statfs(path).read_only {
            Some(Fixed::ReadOnlyDrive)
        } else if loses_set_group(mode, meta.gid()) {
            Some(Fixed::SetGroup)
        } else {
            None
        };
        // By its name alone: `$HOME` may be on a server that no longer answers, and the box at the
        // end says it in any case.
        let home = std::env::var_os("HOME").is_some_and(|home| Path::new(&home).starts_with(path));
        Choices {
            items: vec![Item {
                mode,
                back: crate::readonly::gives_back(path),
                group: acl.and_then(super::group_entry).map_or(7, u32::from),
                for_new: match meta.is_dir() {
                    true => ForNew::read(path),
                    false => ForNew::Umask,
                },
            }],
            ids: Arc::new([Known::of(ItemId::with_birth(meta))].into()),
            group: Some(meta.gid()),
            own_list: acl.is_some(),
            fixed,
            home: home && meta.is_dir(),
            closed: closed_above(path, meta.gid()),
            umask: crate::ops::umask(),
        }
    }

    pub(super) fn with(mut self, one: &Choices) -> Choices {
        self.items.extend(&one.items);
        Arc::make_mut(&mut self.ids).extend(one.ids.iter().map(|(id, it)| (*id, it.clone())));
        self.group = self.group.filter(|_| self.group == one.group);
        self.own_list |= one.own_list;
        self.fixed = self.fixed.or(one.fixed);
        self.home |= one.home;
        self.closed.retain(|c| one.closed.contains(c));
        self
    }

    /// These with a link among the items.
    pub(super) fn beside_a_link(mut self) -> Choices {
        self.fixed = self.fixed.or(Some(Fixed::Link));
        self
    }

    pub fn picked(&self, change: Change, inside: bool) -> Picked {
        Picked { change, inside, items: self.ids.clone(), stays: Arc::default(), umask: self.umask }
    }

    pub fn has_folder(&self) -> bool {
        (self.items.iter()).any(|i| i.mode & libc::S_IFMT == libc::S_IFDIR)
    }

    /// Whether an item's owner may not change it, with Read-only at `read_only` where that moved.
    pub fn read_only(&self, read_only: Option<bool>) -> bool {
        read_only.unwrap_or_else(|| self.items.iter().any(|i| i.mode & 0o200 == 0))
    }

    /// Whether the group's choice and everyone else's take a click.
    pub fn enabled(&self) -> [bool; 2] {
        let live = self.fixed.is_none();
        [live && !self.own_list, live]
    }

    /// The rows of both choices. On the home folder or one above it [`Access::Change`] is none,
    /// unless it is so already: others could then swap what runs as its owner logs on.
    pub fn offered(&self) -> &'static [Access] {
        let writable = |i: &Item| (i.mode | i.back) & 0o022 != 0;
        match self.home && !self.items.iter().any(writable) {
            true => &Access::ALL[..2],
            false => &Access::ALL,
        }
    }

    /// What the group's choice and everyone else's show, with Read-only at `read_only` where that
    /// moved: setting it takes every write bit, clearing it gives back what it took.
    pub fn shown(&self, read_only: Option<bool>) -> [Shown; 2] {
        [3, 0].map(|shift| {
            let mut all = (self.items.iter()).map(|i| shown_of(i.with(read_only), shift));
            let first = all.next().unwrap_or(Shown::Differs);
            match all.all(|one| one == first) {
                true => first,
                false => Shown::Differs,
            }
        })
    }

    /// The labels of the two choices, each with its kept bytes ([`super::Rights::owner`]).
    pub(super) fn labels(&self, names: &Names) -> [(String, usize); 2] {
        let group = match self.group.map(Account::Group) {
            None => (tr!("rights-choice-groups"), 0),
            Some(group) => {
                let name = shown(group, names);
                super::kept_after(&name, tr!("rights-choice-group", name = name.0.as_str()))
            }
        };
        [group, (tr!("rights-choice-others"), 0)]
    }

    pub(super) fn group(&self) -> Option<Account> {
        self.group.map(Account::Group)
    }

    /// What the page says of the hidden items where the home folder or one above it is chosen, and
    /// with `change` picked: that they get nothing, and that others can then reach some.
    pub fn home(&self, change: Change) -> Option<Vec<String>> {
        let opens = change.gives().then(|| tr!("rights-home-opens"));
        let passed = self.passed_inside(change).then(|| tr!("rights-home-new"));
        let lines = [Some(tr!("rights-home")), opens, passed];
        (self.home && self.fixed.is_none()).then(|| lines.into_iter().flatten().collect())
    }

    /// Whether the folders inside pass `change` on where it goes for them too.
    fn passed_inside(&self, change: Change) -> bool {
        let folder = change.applied(libc::S_IFDIR | 0o700);
        change.passes(folder, None, self.umask).is_some()
    }

    /// Whether [`Choices::home`] may say more once a choice is picked, for the room it takes.
    pub fn home_may_pass(&self) -> bool {
        self.offered()
            .iter()
            .any(|a| self.passed_inside(Change { group: Some(*a), others: Some(*a) }))
    }

    /// Whether `access`, picked for the group (`k` 0) or everyone else (1) of folders that show it
    /// already, would yet change what these pass on.
    pub fn renews(&self, k: usize, access: Access) -> bool {
        let mut change = Change::default();
        *[&mut change.group, &mut change.others][k] = Some(access);
        !self.home
            && self.folders().any(|i| match i.for_new {
                ForNew::Umask | ForNew::Passed(_) => {
                    let now = i.for_new.passed();
                    change.passes(change.applied(i.mode), now, self.umask) != now
                }
                ForNew::OwnRules | ForNew::NoDrive => false,
            })
    }

    fn folders(&self) -> impl Iterator<Item = &Item> {
        (self.items.iter()).filter(|i| i.mode & libc::S_IFMT == libc::S_IFDIR)
    }

    /// What the page says of the files and folders made later in the folders among the items, with
    /// `change` picked and Read-only at `read_only` where that moved. None without a folder, and for
    /// the home folder, whose new items a choice never reaches.
    pub fn new_items(&self, change: Change, read_only: Option<bool>) -> Option<String> {
        if self.home || self.fixed.is_some() || !self.has_folder() {
            return None;
        }
        let mut says = [false; 6];
        for i in self.folders() {
            let mode = change.applied(i.with(read_only));
            let now = i.for_new.passed();
            let then = change.passes(mode, now, self.umask);
            let by_umask = Passed::by_umask(self.umask);
            let ends = now.is_some_and(|now| now.exceeds(then.unwrap_or(by_umask)));
            let gets = match i.for_new {
                ForNew::NoDrive => by_umask,
                _ => then.unwrap_or(by_umask),
            };
            // Whom the folder itself keeps out has no use for what is in it.
            let of = [(mode >> 3, gets.group), (mode, gets.others)]
                .map(|(own, gets)| ((own & 7) as u8, gets))
                .into_iter()
                .filter(|(own, _)| own & 1 != 0);
            let less = of.clone().any(|(own, gets)| own & !gets != 0);
            let more = then.is_some() && of.clone().any(|(own, gets)| gets & !own & 2 != 0);
            match i.for_new {
                ForNew::OwnRules => says[0] = true,
                ForNew::NoDrive => says[1] |= less,
                _ if ends => says[2] = true,
                _ if more => says[3] = true,
                _ if less => says[4] = true,
                _ => says[5] |= then.is_some(),
            }
        }
        let text = match says.iter().position(|s| *s) {
            Some(0) => tr!("rights-new-own-rules"),
            Some(1) => tr!("rights-new-drive"),
            Some(2) => tr!("rights-new-end"),
            Some(3) => tr!("rights-new-more"),
            Some(4) => tr!("rights-new-not-yet"),
            Some(_) => tr!("rights-new-passed"),
            None => String::new(),
        };
        Some(text)
    }

    /// With their kept bytes: why a choice is greyed, and which folders keep people out anyway.
    pub fn notes(&self) -> Vec<(String, usize)> {
        let why = match self.fixed {
            Some(Fixed::NotYours) => Some(tr!("rights-fixed-owner")),
            Some(Fixed::ReadOnlyDrive) => Some(tr!("rights-fixed-read-only")),
            Some(Fixed::SetGroup) => Some(tr!("rights-fixed-set-group")),
            Some(Fixed::Link) => Some(tr!("rights-fixed-link")),
            None => self.own_list.then(|| tr!("rights-fixed-list")),
        };
        let closed = self.closed.iter().map(|(folder, out)| {
            let folder = folder.as_str();
            let line = match out {
                Out::Both => tr!("rights-closed", folder = folder),
                Out::AllButItsGroup => tr!("rights-closed-but-own", folder = folder),
                Out::Group => tr!("rights-closed-group", folder = folder),
                Out::Others => tr!("rights-closed-others", folder = folder),
            };
            super::kept_after(&(folder.into(), 0), line)
        });
        (why.into_iter().map(|line| (line, 0))).chain(closed).collect()
    }
}

/// What the class of `mode` at `shift` may do.
fn shown_of(mode: u32, shift: u32) -> Shown {
    let bits = (mode >> shift & 7) as u8;
    match mode & libc::S_IFMT == libc::S_IFDIR {
        true => match bits {
            7 => Shown::Is(Access::Change),
            5 => Shown::Is(Access::Open),
            // Writing to a folder takes the right to enter it.
            0 | 2 => Shown::Is(Access::None),
            odd => Shown::Other(folder_words(odd, mode & libc::S_ISVTX != 0)),
        },
        false => match (bits & 4 != 0, bits & 2 != 0, bits) {
            (true, true, _) => Shown::Is(Access::Change),
            (true, false, _) => Shown::Is(Access::Open),
            (false, _, 0) => Shown::Is(Access::None),
            (false, _, odd) => Shown::Other(file_words(odd)),
        },
    }
}

/// The folders above `path`, an item of the group `gid`, that keep people out, by name: the innermost
/// that keeps out both the group and everyone else, or else the innermost for each. A folder of
/// another group takes the item's for everyone else.
fn closed_above(path: &Path, gid: u32) -> Vec<(String, Out)> {
    let Some(parent) = path.parent().and_then(|p| p.canonicalize().ok()) else {
        return Vec::new();
    };
    let closed: Vec<(&Path, Out)> = (parent.ancestors())
        .filter_map(|dir| {
            let meta = std::fs::metadata(dir).ok()?;
            let shut = [0o010, 0o001].map(|run| meta.mode() & run == 0);
            let out = match (shut, meta.gid() == gid) {
                ([true, true], _) => Out::Both,
                ([false, true], false) => Out::AllButItsGroup,
                ([false, true], true) => Out::Others,
                ([true, false], true) => Out::Group,
                _ => return None,
            };
            Some((dir, out))
        })
        .collect();
    let innermost = |out| closed.iter().find(|(_, o)| *o == out);
    let deciding = match innermost(Out::Both).or_else(|| innermost(Out::AllButItsGroup)) {
        Some(both) => vec![both],
        None => [Out::Group, Out::Others].into_iter().filter_map(innermost).collect(),
    };
    let named = |(dir, out): &(&Path, Out)| {
        let name = dir.file_name().unwrap_or(dir.as_os_str());
        (name.to_string_lossy().into_owned(), *out)
    };
    deciding.into_iter().map(named).collect()
}

fn euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// Whether the kernel takes the set-group bit of an item of `mode` and group `gid` when this user
/// writes its mode, as it does for one who is not in the group.
fn loses_set_group(mode: u32, gid: u32) -> bool {
    if mode & libc::S_ISGID == 0 || euid() == 0 {
        return false;
    }
    // SAFETY: getegid has no preconditions, and a size of 0 only asks for the count.
    let (own, count) = unsafe { (libc::getegid(), libc::getgroups(0, std::ptr::null_mut())) };
    let mut groups = vec![0; usize::try_from(count).unwrap_or(0)];
    // SAFETY: `groups` has room for `count` ids.
    let read = unsafe { libc::getgroups(groups.len() as libc::c_int, groups.as_mut_ptr()) };
    groups.truncate(usize::try_from(read).unwrap_or(0));
    own != gid && !groups.contains(&gid)
}

/// Why an item keeps rights it was to lose or get.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Kept {
    /// It is hidden, directly in the home folder.
    Hidden,
    /// It is the home folder's [`SNAP_DATA`].
    Programs,
    /// A link that is [`Kept::Hidden`], or directly in a folder that is, leads to it.
    LinkedAtHome,
    NotYours,
    OtherDrive,
    /// Its ACL has rules for single people or groups, which the group's choice would move.
    OwnList,
    /// It has another name, in a folder where others can put names.
    Linked,
    /// It has another name, which may be [`Kept::Hidden`].
    LinkedMaybeHidden,
    SetGroup,
    /// Its default ACL is not one that a choice wrote, and stays. The rest of it changed.
    OwnRulesForNew,
    Failed(String),
}

impl Kept {
    pub fn why(&self) -> String {
        match self {
            Kept::Hidden => tr!("rights-spared"),
            Kept::Programs => tr!("rights-kept-programs"),
            Kept::LinkedAtHome => tr!("rights-kept-linked-at-home"),
            Kept::NotYours => tr!("rights-kept-owner"),
            Kept::OtherDrive => tr!("rights-kept-drive"),
            Kept::OwnList => tr!("rights-kept-list"),
            Kept::Linked => tr!("rights-kept-linked"),
            Kept::LinkedMaybeHidden => tr!("rights-kept-linked-maybe-hidden"),
            Kept::SetGroup => tr!("rights-kept-set-group"),
            Kept::OwnRulesForNew => tr!("rights-kept-new"),
            Kept::Failed(why) => why.clone(),
        }
    }
}

/// An item held by an `O_PATH` descriptor, which a rename or a new link at its name leaves alone.
struct Held {
    file: File,
    /// Leads to what `file` holds: an `O_PATH` descriptor takes no `fchmod`.
    at: PathBuf,
    st: libc::stat,
    item: ItemId,
    for_new: ForNew,
}

#[derive(Clone, Copy)]
struct Wanted {
    stand: Stand,
    /// The write bits its Read-only note loses.
    unnoted: u32,
}

impl Held {
    fn new(fd: OwnedFd) -> io::Result<Held> {
        let at = PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()));
        let file = File::from(fd);
        let (st, item) = Held::look(&file)?;
        let for_new = match st.st_mode & libc::S_IFMT {
            libc::S_IFDIR => ForNew::read(&at),
            _ => ForNew::Umask,
        };
        Ok(Held { file, at, st, item, for_new })
    }

    fn look(file: &File) -> io::Result<(libc::stat, ItemId)> {
        Ok((at::stat_fd(file.as_fd())?, ItemId::with_birth(&file.metadata()?)))
    }

    fn look_again(&mut self) -> io::Result<()> {
        (self.st, self.item) = Held::look(&self.file)?;
        Ok(())
    }

    fn open(dir: BorrowedFd, name: &CStr) -> io::Result<Held> {
        Held::new(at::open_at(dir, name, libc::O_PATH | libc::O_NOFOLLOW)?)
    }

    fn top(path: &Path) -> io::Result<Held> {
        let held = Held::open(at::cwd(), &at::c_path(path)?)?;
        match held.kind() {
            libc::S_IFLNK => Err(io::Error::from_raw_os_error(libc::ELOOP)),
            _ => Ok(held),
        }
    }

    fn kind(&self) -> u32 {
        self.st.st_mode & libc::S_IFMT
    }

    fn id(&self) -> FileId {
        (self.st.st_dev, self.st.st_ino)
    }

    fn mode(&self) -> u32 {
        self.st.st_mode & MODE
    }

    fn stand(&self) -> Stand {
        Stand { mode: self.mode(), passed: self.for_new.passed() }
    }

    fn write(&mut self, to: Wanted) -> io::Result<()> {
        let Stand { mode, passed } = to.stand;
        // What it takes goes first, whatever becomes of the rest, and what it gives last.
        let now = self.for_new.passed();
        let took = self.pass(now.zip(passed).map(|(now, then)| now.meet(then)));
        let wrote = crate::readonly::change_mode(&self.file, &self.at, mode, to.unnoted);
        // On an overlay the write may have made the copy that a file's birth is read from.
        self.look_again()?;
        wrote?;
        if self.mode() != mode {
            return Err(io::Error::other(tr!("rights-drive")));
        }
        took?;
        self.pass(passed)
    }

    /// Has a folder pass `passed` on, unless rules of its own or its drive settle that.
    fn pass(&mut self, passed: Option<Passed>) -> io::Result<()> {
        let may = matches!(self.for_new, ForNew::Umask | ForNew::Passed(_));
        if !may || self.for_new.passed() == passed {
            return Ok(());
        }
        let wrote = passing::write(&self.at, passed);
        self.for_new = ForNew::read(&self.at);
        wrote
    }

    fn same(&self) -> Wanted {
        Wanted { stand: self.stand(), unnoted: 0 }
    }

    /// What `picked` makes of it, and why it keeps part of what it has or all.
    fn wanted(&self, picked: &Picked) -> io::Result<(Wanted, Option<Kept>)> {
        let mode = self.st.st_mode;
        let (same, mut change) = (self.same(), picked.change);
        if self.st.st_uid != euid() {
            return Ok((same, Some(Kept::NotYours)));
        }
        if loses_set_group(mode, self.st.st_gid) {
            return Ok((same, Some(Kept::SetGroup)));
        }
        let own_list = change.group.is_some() && super::own_list(&self.at)?.is_some();
        if own_list {
            change.group = None;
        }
        let mode = change.applied(mode);
        let now = self.for_new.passed();
        let passed = match self.kind() {
            libc::S_IFDIR => change.passes(mode, now, picked.umask),
            _ => None,
        };
        let wanted = Wanted {
            stand: Stand {
                mode,
                passed: match passed.is_some() && picked.stays().homes.contains(&self.id()) {
                    // What is made in the home folder may be hidden.
                    true => now.zip(passed).map(|(now, then)| now.meet(then)),
                    false => passed,
                },
            },
            unnoted: change.takes_back(),
        };
        Ok((wanted, own_list.then_some(Kept::OwnList)))
    }
}

/// A mode written: of the item `rel` under the changed folder, or empty for the item itself.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(into = "crate::undo::format::Row", try_from = "crate::undo::format::Row")]
pub struct Moded {
    pub(crate) rel: PathBuf,
    pub(crate) id: ItemId,
    pub(crate) group: u32,
    pub(crate) was: Stand,
    pub(crate) left: Stand,
}

/// How an item stands before its Properties writes, for their Undo.
pub struct Before(FileId, Stand);

impl Before {
    pub fn read(path: &Path) -> Option<Before> {
        let held = Held::top(path).ok()?;
        Some(Before(held.id(), held.stand()))
    }

    /// The Undo of what they made of its mode, the item now at `path`; None when they left it.
    pub fn undo(&self, path: &Path) -> Option<Undoable> {
        let held = Held::top(path).ok()?;
        let left = held.stand();
        (held.id() == self.0 && left != self.1).then(|| Undoable::Allowed {
            path: path.into(),
            items: Arc::new([Moded {
                rel: PathBuf::new(),
                id: held.item,
                group: held.st.st_gid,
                was: self.1,
                left,
            }]),
        })
    }
}

/// The undo history's room for one job's changes, all counted before the first is written.
#[derive(Clone, Debug)]
pub struct Room {
    taken: Arc<AtomicU64>,
    most: u64,
}

impl Default for Room {
    fn default() -> Room {
        Room::of(crate::undo::LARGEST_ENTRY)
    }
}

impl Room {
    pub fn of(most: u64) -> Room {
        Room { taken: Arc::default(), most }
    }

    /// Counts what Undo keeps of [`allow_inside`] of the same `path` and `picked`.
    pub(crate) fn count(&self, path: &Path, picked: &Picked, m: &Meter) {
        let mut walk = Walk::new(picked, Writes::Counted(0));
        // An error is the change's own to report.
        let _ = picked.hold(path).and_then(|top| walk.run(top, m));
        if let Writes::Counted(bytes) = walk.writes {
            self.taken.fetch_add(bytes, Ordering::Relaxed);
        }
    }

    pub(crate) fn is_enough(&self) -> bool {
        self.taken.load(Ordering::Relaxed) <= self.most
    }
}

/// What a change of everything inside a folder did.
#[derive(Debug, Default)]
pub struct Allowed {
    pub undo: Option<Undoable>,
    /// The items that keep what they had, by their path from the folder's own name on.
    pub kept: Vec<(PathBuf, Kept)>,
}

/// Names the items a change left alone, each reason once, home's hidden items in one line.
pub fn kept_box(kept: &[(PathBuf, Kept)]) -> Option<(String, Message)> {
    let mut items = ByReason::default();
    let mut count = 0;
    for (path, kept) in kept.iter().filter(|(_, k)| *k != Kept::Hidden) {
        let (name, why) = (path.display().to_string(), kept.why());
        let line = format!("{name}: {why}");
        items.add(Reason::Allow(why), name, || line);
        count += 1;
    }
    let named = (count > 0).then(|| {
        (items.message()).within(|items| tr!("rights-kept", count = count, items = items))
    });
    let hidden = (count < kept.len()).then(|| Message::from(Kept::Hidden.why()));
    let text = match (hidden, named) {
        (Some(hidden), Some(named)) => hidden.then(named),
        (one, other) => one.or(other)?,
    };
    Some((tr!("rights-kept-title"), text))
}

/// What a walk does with the modes it is to write.
enum Writes {
    /// Writes them, and notes what it wrote for Undo.
    Noted(Vec<Moded>),
    /// Writes them; Undo has no room for them.
    Unnoted,
    /// Writes none, and counts the bytes they take in the undo history.
    Counted(u64),
}

/// A walk through everything inside a folder.
struct Walk<'a> {
    picked: &'a Picked,
    writes: Writes,
    kept: Vec<(PathBuf, Kept)>,
}

/// A folder being walked. What the change takes from it goes before its contents and what it gives
/// after them, so nobody gets in while the walk is inside.
struct Level {
    /// None for one far above the walk, which holds [`OPEN_LEVELS`] folders at most.
    held: Option<Held>,
    id: FileId,
    rel: PathBuf,
    names: Vec<(CString, bool)>,
    /// Others can add names to it.
    shared: bool,
    /// It is a home folder of [`Stays`], or inside one the change goes for.
    at_home: bool,
    then: Wanted,
}

impl Walk<'_> {
    fn new(picked: &Picked, writes: Writes) -> Walk<'_> {
        Walk { picked, writes, kept: Vec::new() }
    }

    fn write(&mut self, held: &mut Held, rel: &Path, to: Wanted) {
        let was = held.stand();
        let moded = |held: &Held| Moded {
            rel: rel.to_path_buf(),
            id: held.item,
            group: held.st.st_gid,
            was,
            left: held.stand(),
        };
        if let Writes::Counted(bytes) = &mut self.writes {
            held.st.st_mode = held.st.st_mode & !MODE | to.stand.mode;
            if matches!(held.for_new, ForNew::Umask | ForNew::Passed(_)) {
                held.for_new = to.stand.passed.map_or(ForNew::Umask, ForNew::Passed);
            }
            if held.stand() != was {
                *bytes += crate::undo::moded_bytes(&moded(held));
            }
            return;
        }
        if let Err(e) = held.write(to) {
            self.failed(rel, &e);
        }
        if let Writes::Noted(all) = &mut self.writes
            && held.stand() != was
        {
            all.push(moded(held));
        }
    }

    fn keeps(&mut self, rel: &Path, kept: Kept) {
        self.kept.push((rel.to_path_buf(), kept));
    }

    fn failed(&mut self, rel: &Path, e: &io::Error) {
        self.keeps(rel, Kept::Failed(reprisekit::ioerr::why(e)));
    }

    /// Goes through the folder `top` and the files and folders in it that are this user's and on its
    /// drive, following no link, until a cancel of `m`.
    fn run(&mut self, top: Held, m: &Meter) -> io::Result<()> {
        if top.kind() != libc::S_IFDIR {
            return Err(io::Error::from_raw_os_error(libc::ENOTDIR));
        }
        if top.st.st_uid != euid() {
            return Err(io::Error::other(Kept::NotYours.why()));
        }
        let mount = Mount::of(top.file.as_fd())?;
        let stays = self.picked.stays();
        // Several folders of the home folder stand for it.
        let above = Some(()).filter(|()| self.picked.items.len() > 1);
        let above = above.and_then(|()| Held::open(top.file.as_fd(), c"..").ok());
        let is_home = |held: &Held| stays.homes.contains(&held.id());
        let at_home = is_home(&top) || above.as_ref().is_some_and(is_home);
        let top = self.enter(top, PathBuf::new(), at_home);
        let mut levels: Vec<Level> = top.into_iter().collect();
        while let Some(level) = levels.last_mut() {
            if m.hold().is_err() {
                break;
            }
            let (Some(dir), Some((name, _))) = (&level.held, level.names.pop()) else {
                if let Some(done) = levels.pop() {
                    self.leave(done, levels.last_mut(), mount);
                }
                continue;
            };
            let rel = level.rel.join(OsStr::from_bytes(name.to_bytes()));
            if let Some(why) = stays.named(level.id, name.to_bytes()) {
                self.keeps(&rel, why);
                continue;
            }
            let mut held = match Held::open(dir.file.as_fd(), &name) {
                Ok(held) => held,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => {
                    self.failed(&rel, &e);
                    continue;
                }
            };
            let kind = held.kind();
            if kind != libc::S_IFDIR && !matches!(self.writes, Writes::Counted(_)) {
                m.removed();
            }
            // A socket or a pipe is a program's door, not a document.
            if !matches!(kind, libc::S_IFDIR | libc::S_IFREG) {
                continue;
            }
            if let Some(why) = stays.linked(held.id()) {
                self.keeps(&rel, why);
            } else if Mount::with(held.file.as_fd(), &held.st) != mount {
                self.keeps(&rel, Kept::OtherDrive);
            } else if kind == libc::S_IFDIR {
                let at_home = level.at_home || is_home(&held);
                levels.extend(self.enter(held, rel, at_home));
                if let Some(far) = levels.len().checked_sub(OPEN_LEVELS + 1) {
                    levels[far].held = None;
                }
            } else if held.st.st_nlink > 1 && level.shared && held.st.st_uid == euid() {
                self.keeps(&rel, Kept::Linked);
            } else if held.st.st_nlink > 1 && level.at_home && held.st.st_uid == euid() {
                self.keeps(&rel, Kept::LinkedMaybeHidden);
            } else {
                match held.wanted(self.picked) {
                    Ok((new, kept)) => {
                        self.write(&mut held, &rel, new);
                        self.kept.extend(kept.map(|k| (rel, k)));
                    }
                    Err(e) => self.failed(&rel, &e),
                }
            }
        }
        Ok(())
    }

    /// None for another person's folder, which they can fill while the walk is in it.
    fn enter(&mut self, mut held: Held, rel: PathBuf, at_home: bool) -> Option<Level> {
        let (was, shared) = (held.stand(), held.mode() & 0o022 != 0);
        let then = match held.wanted(self.picked) {
            Ok((_, Some(Kept::NotYours))) => {
                self.keeps(&rel, Kept::NotYours);
                return None;
            }
            Ok((new, kept)) => {
                self.kept.extend(kept.map(|k| (rel.clone(), k)));
                new
            }
            Err(e) => {
                self.failed(&rel, &e);
                held.same()
            }
        };
        if held.for_new == ForNew::OwnRules && !rel.as_os_str().is_empty() {
            self.keeps(&rel, Kept::OwnRulesForNew);
        }
        let flags = libc::O_RDONLY | libc::O_DIRECTORY;
        let names = at::open_at(held.file.as_fd(), c".", flags)
            .and_then(|dir| entries_at(dir.as_fd()))
            .inspect_err(|e| self.failed(&rel, e));
        let first = Wanted {
            stand: Stand {
                mode: was.mode & then.stand.mode,
                passed: (was.passed.zip(then.stand.passed)).map(|(was, then)| was.meet(then)),
            },
            ..then
        };
        self.write(&mut held, &rel, first);
        Some(Level {
            id: held.id(),
            held: Some(held),
            rel,
            names: names.unwrap_or_default(),
            shared,
            at_home,
            then,
        })
    }

    /// Gives the walked folder `done` its rights, and opens `above` again where it was let go.
    fn leave(&mut self, mut done: Level, above: Option<&mut Level>, mount: Mount) {
        if let Some(held) = &mut done.held {
            self.write(held, &done.rel, done.then);
        }
        let Some(above) = above.filter(|a| a.held.is_none()) else {
            return;
        };
        let up = (done.held.as_ref()).map(|held| Held::open(held.file.as_fd(), c".."));
        let same = |up: &Held| up.id() == above.id && Mount::with(up.file.as_fd(), &up.st) == mount;
        match up {
            Some(Ok(up)) if same(&up) => above.held = Some(up),
            Some(Err(e)) => self.failed(&above.rel, &e),
            _ => self.keeps(&above.rel, Kept::Failed(tr!("rights-kept-moved"))),
        }
    }
}

/// Writes `picked` to the folder `path` and to everything inside ([`Walk::run`]), stopping at a
/// cancel of `m` with the Undo of what it wrote, or with none unless `undo`.
pub(crate) fn allow_inside(
    path: &Path,
    picked: &Picked,
    undo: bool,
    m: &Meter,
) -> io::Result<Allowed> {
    let writes = match undo {
        true => Writes::Noted(Vec::new()),
        false => Writes::Unnoted,
    };
    let mut walk = Walk::new(picked, writes);
    walk.run(picked.hold(path)?, m)?;
    let name = Path::new(path.file_name().unwrap_or(path.as_os_str()));
    let shown = |rel: PathBuf| match rel.as_os_str().is_empty() {
        true => name.to_path_buf(),
        false => name.join(rel),
    };
    let undo = match walk.writes {
        Writes::Noted(all) if !all.is_empty() => {
            Some(Undoable::Allowed { path: path.into(), items: all.into() })
        }
        _ => None,
    };
    Ok(Allowed { undo, kept: (walk.kept.into_iter()).map(|(rel, k)| (shown(rel), k)).collect() })
}

/// Gives each of `items` its mode back, the last written first; returns the reversal, and a message
/// naming those that changed since. One that has its mode already, from a cancelled Undo, counts.
pub(crate) fn take_back(path: &Path, items: &[Moded]) -> io::Result<(Vec<Moded>, Option<Message>)> {
    let top = Held::top(path)?;
    let name = Path::new(path.file_name().unwrap_or(path.as_os_str()));
    let (mut back, mut changed) = (Vec::new(), Vec::new());
    for it in items.iter().rev() {
        crate::progress::step();
        if crate::progress::current().is_some_and(|m| m.hold().is_err()) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let done = match it.rel.as_os_str().is_empty() {
            true => Held::top(path),
            false => under(&top, &it.rel),
        }
        .and_then(|mut held| given_back(&mut held, it));
        match done {
            Ok(()) => back.push(Moded { was: it.left, left: it.was, ..it.clone() }),
            Err(e) => {
                let shown = match it.rel.as_os_str().is_empty() {
                    true => name.to_path_buf(),
                    false => name.join(&it.rel),
                };
                let why = match e.kind() {
                    io::ErrorKind::NotFound => tr!("undo-rights-gone"),
                    _ => reprisekit::ioerr::why(&e),
                };
                changed.push(format!("{}: {why}", shown.display()));
            }
        }
    }
    if let ([], Some(line)) = (&back[..], changed.first()) {
        return Err(io::Error::other(on_a_line(line)));
    }
    let (some, rest) = changed.split_at(changed.len().min(LeftOut::NAMED));
    let some: Vec<_> = some.iter().map(|line| on_a_line(line)).collect();
    let told = (!some.is_empty()).then(|| {
        Message::list(&some, rest.len()).within(|items| tr!("undo-rights-part", items = items))
    });
    Ok((back, told))
}

fn under(top: &Held, rel: &Path) -> io::Result<Held> {
    let resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_XDEV;
    let flags = libc::O_PATH | libc::O_NOFOLLOW;
    Held::new(at::open_resolved(top.file.as_fd(), &at::c_path(rel)?, flags, resolve)?)
}

fn given_back(held: &mut Held, it: &Moded) -> io::Result<()> {
    let now = held.stand();
    // The owner's, the group's and everyone else's bits only: no Undo makes a set-user program.
    let was = Stand { mode: now.mode & !0o777 | it.was.mode & 0o777, ..it.was };
    let same_item = held.id() == it.id.file && !it.id.born_apart(&held.item);
    let same = same_item && held.st.st_gid == it.group;
    if same && now == was {
        return Ok(());
    }
    let ours = held.st.st_uid == euid() && !loses_set_group(now.mode, held.st.st_gid);
    if !same || now != it.left || !ours {
        return Err(io::Error::other(tr!("undo-rights-changed")));
    }
    if (now.mode ^ was.mode) & 0o070 != 0 && super::own_list(&held.at)?.is_some() {
        return Err(io::Error::other(Kept::OwnList.why()));
    }
    held.write(Wanted { stand: was, unnoted: 0 })
}

#[cfg(test)]
#[path = "change_tests.rs"]
mod tests;
