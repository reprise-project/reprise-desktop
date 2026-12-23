//! The folder tree shared by every `TreeView` over a `Place` chain (the Folders pane and the
//! Move/Copy picker): building it, filling a node lazily, and walking it down to the place it
//! should show. The caller hands over its own `TreeView` and place table plus an [`Inputs`] borrow;
//! `window::draw` hands the Explorer's tree to `reprisekit::controls::treeview`, and `place`
//! decides what a place is.

use crate::place::{self, Place, list};
use repriseapp::listjob::Job;
use reprisefs::places::DriveKind;
use reprisekit::controls::treeview::{self, Node, TreeView};
use reprisekit::icontheme::IconCache;
use reprisekit::raster::Canvas;
use reprisekit::tr;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The place each tree node stands for, by `Node::id`, the nodes wearing a blank stand-in
/// until their icons land ([`land_icons`]), and the size the nodes wear their icons at.
#[derive(Clone, Debug, PartialEq)]
pub struct Places {
    at: Vec<Place>,
    /// A waiting node's place: the theme names it tries before its place's own icon, and the
    /// name still decoding.
    waiting: HashMap<Place, (Vec<String>, String)>,
    /// The nodes' icon size, logical px ([`treeview::icon_px`]); a host that changes it calls
    /// [`refetch_icons`].
    pub px: i32,
    /// The navigation pane's Favorites heading waits on its icon.
    heading: bool,
    /// A folder picker's tree: it leaves out the places nothing can be put in (Recycle Bin,
    /// Network, compressed folders).
    pub targets_only: bool,
    /// The nodes their parent's read found to be mount points ([`Own::Mount`]), which the UI
    /// thread never looks at: a mount may never answer.
    mounts: HashSet<Place>,
}

impl Default for Places {
    fn default() -> Places {
        Places::from(Vec::new())
    }
}

impl std::ops::Deref for Places {
    type Target = Vec<Place>;
    fn deref(&self) -> &Vec<Place> {
        &self.at
    }
}

impl From<Vec<Place>> for Places {
    fn from(at: Vec<Place>) -> Places {
        Places {
            at,
            waiting: HashMap::new(),
            px: treeview::ICON_PX,
            heading: false,
            targets_only: false,
            mounts: HashSet::new(),
        }
    }
}

impl Places {
    /// Whether `place`'s node is a mount point, as its parent's read found.
    pub fn is_mount(&self, place: &Place) -> bool {
        self.mounts.contains(place)
    }
}

impl std::ops::DerefMut for Places {
    fn deref_mut(&mut self) -> &mut Vec<Place> {
        &mut self.at
    }
}

/// What building or filling a tree needs to know about the world, borrowed from whichever host owns
/// the places (they differ per host only in tests; Explorer and the folder picker share one scan).
pub struct Inputs<'a> {
    pub show_hidden: bool,
    pub drives: &'a [reprisefs::places::Drive],
    pub volumes: &'a reprisefs::udisks::Snapshot,
    pub shares: &'a [reprisefs::netshare::Share],
    pub drive_mounts: &'a [PathBuf],
    /// The phones and cameras plugged in, which Computer lists mounted or not.
    pub portable: &'a [reprisefs::portable::Device],
    /// What makes compressed folders nodes; `None` lists folders only.
    pub archives: Option<Archives<'a>>,
}

/// The MIME globs that name a compressed folder, and the archive listings its node reads its
/// folders from ([`reprisefs::archive::Listings::entries_beside`]).
#[derive(Clone, Copy)]
pub struct Archives<'a> {
    pub globs: &'a reprisefs::apps::MimeDb,
    pub listings: &'a reprisefs::archive::Listings,
}

impl Archives<'_> {
    fn opens(&self, name: &str) -> bool {
        compressed_name(self.globs, name.as_ref())
    }
}

/// Whether a file called `name` opens as a compressed folder, by its name alone.
pub fn compressed_name(globs: &reprisefs::apps::MimeDb, name: &std::ffi::OsStr) -> bool {
    (name.to_str().and_then(|n| globs.mime_of_name(n)))
        .is_some_and(|m| reprisefs::archive::opens_as_folder(&m, &[]))
}

/// [`Inputs`] owned, for a read on a listing thread.
pub struct World {
    /// The scale icon files are decoded at.
    pub scale: i32,
    /// The size icon files are decoded at, logical px ([`Places::px`]).
    pub px: i32,
    pub show_hidden: bool,
    pub drives: Vec<reprisefs::places::Drive>,
    pub volumes: reprisefs::udisks::Snapshot,
    pub shares: Vec<reprisefs::netshare::Share>,
    pub drive_mounts: Vec<PathBuf>,
    pub portable: Vec<reprisefs::portable::Device>,
    pub globs: Arc<reprisefs::apps::MimeDb>,
    pub listings: reprisefs::archive::Listings,
    /// The folders the list gives their own icons ([`reprisefs::places::special_folders`]).
    pub specials: Vec<(PathBuf, &'static str)>,
    /// A folder picker's read ([`Places::targets_only`]): compressed folders are no nodes.
    pub targets_only: bool,
}

impl World {
    pub fn inputs(&self) -> Inputs<'_> {
        Inputs {
            show_hidden: self.show_hidden,
            drives: &self.drives,
            volumes: &self.volumes,
            shares: &self.shares,
            drive_mounts: &self.drive_mounts,
            portable: &self.portable,
            archives: (!self.targets_only).then_some(Archives {
                globs: &self.globs,
                listings: &self.listings,
            }),
        }
    }
}

fn tree_node(
    places: &mut Places,
    label: &str,
    place: Place,
    has_children: bool,
    own: &Own,
    icons: &mut IconCache,
) -> Node {
    let id = places.len() as u64;
    let (icon, open_icon) = wear(places, &place, own, icons);
    places.push(place);
    Node {
        label: label.to_string(),
        icon,
        open_icon,
        has_children,
        expanded: false,
        children: Vec::new(),
        id,
        greyed: false,
    }
}

/// A node's closed and open icons at `px` and `icons`' scale, Reprise's own picture where the
/// theme has none; Err names one still decoding off the loop.
fn node_icons(place: &Place, icons: &mut IconCache, px: i32) -> Result<Worn, String> {
    let name = place.icon_name();
    let icon = unread(icons, name, px);
    let own = |icon: Option<Canvas>, icons: &IconCache| {
        icon.or_else(|| Some(reprisekit::art::standin::draw(&[name], px, icons.scale())))
    };
    if name != "folder" {
        let icon = own(icon?, icons);
        return Ok((icon.clone(), icon));
    }
    // Both asked for before either answers, so they decode in one batch.
    let open_icon = unread(icons, "folder-open", px);
    let icon = own(icon?, icons);
    Ok((icon.clone(), open_icon?.or(icon)))
}

/// A node's closed and open icons.
type Worn = (Option<Canvas>, Option<Canvas>);

/// Theme icon `name` at `px` from `icons` without decoding an SVG here
/// ([`IconCache::get_unread`]); Err with the name while it decodes.
fn unread(icons: &mut IconCache, name: &str, px: i32) -> Result<Option<Canvas>, String> {
    let icon = icons.get_unread(name, px).ok_or_else(|| name.to_string())?;
    Ok(icon.map(Arc::unwrap_or_clone))
}

/// A folder node's own icon (`meta::folder_icon`) or special-folder icon, or a drive's kind's,
/// read with its parent's children.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Own {
    #[default]
    None,
    /// Theme names, best first: the folder's own, then its special-folder icon, or a drive's.
    Named(Vec<String>),
    /// An icon file, decoded at the read's size and scale.
    File(Option<Canvas>),
    /// None read: the folder is a mount point ([`Places::is_mount`]).
    Mount,
    /// Not read (a pinned folder that is not special): any mark a read set stays.
    Unread,
}

impl Own {
    /// `place`'s own icon, an icon file decoded at `art` (logical px, scale), else its icon among
    /// `specials`. A drive or other mount point is [`Own::Mount`], unread: the mount may never
    /// answer.
    fn read(place: &Place, inp: &Inputs, art: (i32, i32), specials: &[(PathBuf, &str)]) -> Own {
        let Place::Folder(dir) = place else {
            return Own::None;
        };
        if inp.drive_mounts.contains(dir) || reprisefs::listing::is_mount_root(dir) {
            return Own::Mount;
        }
        let special = special(dir, specials);
        match reprisefs::meta::folder_icon(dir) {
            Some(f) if f.starts_with('/') => Own::File(reprisekit::icontheme::decode_file(
                std::path::Path::new(&f),
                art.0,
                art.1,
            )),
            own => match own.into_iter().chain(special).collect::<Vec<_>>() {
                names if names.is_empty() => Own::None,
                names => Own::Named(names),
            },
        }
    }
}

/// [`node_icons`] with the folder's own or special-folder icon worn instead, the first the theme
/// carries or its file decoded; open or closed alike. Err names one still decoding.
fn worn_icons(
    place: &Place,
    names: &[String],
    file: Option<&Canvas>,
    icons: &mut IconCache,
    px: i32,
) -> Result<Worn, String> {
    let mut icon = file.cloned();
    for n in names {
        if icon.is_some() {
            break;
        }
        icon = unread(icons, n, px)?;
    }
    match icon {
        Some(icon) => Ok((Some(icon.clone()), Some(icon))),
        None => node_icons(place, icons, px),
    }
}

/// [`worn_icons`] for `place`'s node, blank stand-ins noted in `places` while a name decodes.
fn wear(places: &mut Places, place: &Place, own: &Own, icons: &mut IconCache) -> Worn {
    let (names, file) = match own {
        Own::None | Own::Mount | Own::Unread => (&[][..], None),
        Own::Named(names) => (&names[..], None),
        Own::File(art) => (&[][..], art.as_ref()),
    };
    match worn_icons(place, names, file, icons, places.px) {
        Ok(worn) => {
            places.waiting.remove(place);
            worn
        }
        Err(on) => {
            places.waiting.insert(place.clone(), (names.to_vec(), on));
            let s = icons.scale();
            let px = places.px;
            let blank = Canvas::new((px * s) as u32, (px * s) as u32).at_scale(s);
            (Some(blank.clone()), Some(blank))
        }
    }
}

/// Every node fetches its icons again from `icons`, now at another scale or size
/// ([`Places::px`]). A special folder among `specials` keeps its own or special icon
/// ([`special_read`], files decoded at `art`); another folder's own or a drive's gives way to the
/// plain folder until its parent is filled again.
pub fn refetch_icons(
    tree: &mut TreeView,
    places: &mut Places,
    icons: &mut IconCache,
    inp: &Inputs,
    art: (i32, i32),
    specials: &[(PathBuf, &str)],
) {
    places.waiting.clear();
    walk_icons(&mut tree.roots, places, icons, &mut |p| {
        Some(special_read(p, inp, art, specials))
    });
    land_heading(tree, places, icons, true);
}

/// The Favorites heading takes its icon once it decoded, or afresh with `again`: true when it
/// changed.
fn land_heading(
    tree: &mut TreeView,
    places: &mut Places,
    icons: &mut IconCache,
    again: bool,
) -> bool {
    match tree.roots.first_mut() {
        Some(n) if (again || places.heading) && places.get(n.id as usize).is_none() => {
            heading_icon(n, places, icons)
        }
        _ => false,
    }
}

/// Nodes wearing a stand-in take their icons once the names they wait on landed in `icons`
/// ([`IconCache::put_icons`]): true when one changed. Cheap while none did.
pub fn land_icons(tree: &mut TreeView, places: &mut Places, icons: &mut IconCache) -> bool {
    let heading = land_heading(tree, places, icons, false);
    let on: HashSet<&String> = places.waiting.values().map(|(_, on)| on).collect();
    let ready: HashSet<String> = (on.into_iter())
        .filter(|n| icons.get_unread(n, places.px).is_some())
        .cloned()
        .collect();
    if ready.is_empty() {
        return heading;
    }
    let mut landed = HashMap::new();
    places.waiting.retain(|place, (names, on)| {
        let done = ready.contains(on);
        if done {
            landed.insert(place.clone(), Own::Named(std::mem::take(names)));
        }
        !done
    });
    heading
        | walk_icons(&mut tree.roots, places, icons, &mut |p| {
            landed.get(p).cloned()
        })
}

/// Gives each node whose place `own` answers for the icons it wears with that: true when one
/// changed.
fn walk_icons(
    nodes: &mut [Node],
    places: &mut Places,
    icons: &mut IconCache,
    own: &mut impl FnMut(&Place) -> Option<Own>,
) -> bool {
    let mut changed = false;
    for n in nodes {
        if let Some(place) = places.get(n.id as usize)
            && let Some(own) = own(place)
        {
            let place = place.clone();
            let worn = wear(places, &place, &own, icons);
            changed |= (n.icon.clone(), n.open_icon.clone()) != worn;
            (n.icon, n.open_icon) = worn;
        }
        changed |= walk_icons(&mut n.children, places, icons, own);
    }
    changed
}

/// Build a tree rooted at the Desktop, its own node expanded and the root selected. Its children
/// are read off the host's loop: a symlink among them may point into a mount that never answers.
pub fn build(tree: &mut TreeView, places: &mut Places, icons: &mut IconCache) {
    *places = Places {
        px: places.px,
        targets_only: places.targets_only,
        ..Places::default()
    };
    let mut root = tree_node(
        places,
        &tr!("folder-tree-build-desktop"),
        Place::Desktop,
        true,
        &Own::None,
        icons,
    );
    root.expanded = true;
    tree.roots = vec![root];
    tree.selected = Some(vec![0]);
}

/// Places with the labels they show under.
pub type Named = Vec<(String, Place)>;

/// The theme icon the navigation pane's Favorites heading wears.
const FAVORITES_ICON: &str = "user-bookmarks";

/// Build the navigation pane ([`treeview::Style::Nav`]): a Favorites heading, open, holding
/// `favorites` (none of them opens; a special folder among `specials` wears [`special_read`]'s
/// icon, files decoded at `art`), then a root per place of `groups` (Computer and the like),
/// each closed and read when opened. The heading stands for no place: a click on it picks it
/// and goes nowhere.
#[allow(clippy::too_many_arguments)]
pub fn build_nav(
    tree: &mut TreeView,
    places: &mut Places,
    icons: &mut IconCache,
    favorites: Named,
    groups: Named,
    inp: &Inputs,
    art: (i32, i32),
    specials: &[(PathBuf, &str)],
) {
    *places = Places {
        px: places.px,
        ..Places::default()
    };
    let kids = (favorites.into_iter())
        .map(|(label, p)| {
            let own = special_read(&p, inp, art, specials);
            tree_node(places, &label, p, false, &own, icons)
        })
        .collect();
    let mut heading = Node {
        label: tr!("folder-tree-favorites"),
        has_children: true,
        expanded: true,
        children: kids,
        id: u64::MAX,
        ..Node::default()
    };
    heading_icon(&mut heading, places, icons);
    let mut roots = vec![heading];
    for (label, p) in groups {
        let opens = matches!(p, Place::Computer | Place::Home | Place::Folder(_));
        roots.push(tree_node(places, &label, p, opens, &Own::None, icons));
    }
    *tree = TreeView::new(roots, treeview::Style::Nav);
}

/// Lists `favorites` under [`build_nav`]'s Favorites heading again, as [`fill_with`] fills a node:
/// a row whose place stays keeps its node and the selection on it.
pub fn refill_favorites(
    tree: &mut TreeView,
    places: &mut Places,
    icons: &mut IconCache,
    favorites: Named,
    inp: &Inputs,
    art: (i32, i32),
    specials: &[(PathBuf, &str)],
) {
    let kids = (favorites.into_iter())
        .map(|(label, p)| {
            let own = special_read(&p, inp, art, specials);
            (label, p, Some(false), own)
        })
        .collect();
    fill_with(tree, places, vec![0], kids, inp, icons);
}

/// `dir`'s icon among `specials` (Downloads wears `folder-download`).
fn special(dir: &Path, specials: &[(PathBuf, &str)]) -> Option<String> {
    (specials.iter())
        .find(|(d, _)| d == dir)
        .map(|(_, n)| n.to_string())
}

/// A special folder's own icon or its icon among `specials`, read as [`Own::read`] reads a
/// node's; [`Own::Unread`] for any other place. Only a special folder is read: another may sit on
/// a mount that never answers.
fn special_read(place: &Place, inp: &Inputs, art: (i32, i32), specials: &[(PathBuf, &str)]) -> Own {
    match place {
        Place::Folder(dir) if special(dir, specials).is_some() => {
            Own::read(place, inp, art, specials)
        }
        _ => Own::Unread,
    }
}

/// The Favorites heading's icon, or none while it decodes ([`Places::heading`] waits on it).
fn heading_icon(n: &mut Node, places: &mut Places, icons: &mut IconCache) -> bool {
    let icon = unread(icons, FAVORITES_ICON, places.px).ok().flatten();
    places.heading = icon.is_none();
    let changed = n.icon != icon;
    (n.icon, n.open_icon) = (icon.clone(), icon);
    changed
}

/// Read a tree node's children. The Desktop holds the rows its view lists for the shell places
/// ([`place::desktop_places`]), then its own subfolders; Computer holds the rows its view lists. A
/// child that was there before keeps its node (open or not, with what it holds), and a selection
/// below the node follows its child to the new row, or lands on the node when that child is gone.
pub fn fill(
    tree: &mut TreeView,
    places: &mut Places,
    path: Vec<usize>,
    inp: &Inputs,
    icons: &mut IconCache,
) -> bool {
    let Some(node) = tree.node(&path) else {
        return false;
    };
    let held: Vec<(&Place, Held)> = held_children(node, places).collect();
    let specials = crate::place::user_dirs().special_folders();
    let kids = read_kids(
        &places[node.id as usize],
        inp,
        &held,
        (places.px, icons.scale()),
        &specials,
    );
    fill_with(tree, places, path, kids, inp, icons)
}

/// What a node shows of a child it holds, for [`read_kids`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Held {
    /// Its children were read.
    Read,
    /// It shows a + unread.
    Plus,
    /// It shows no +: it held no folder when last asked or read.
    Bare,
}

/// The places of `node`'s children with what the node shows of each, which a new read of `node`
/// passes to [`read_kids`].
pub fn held_children<'a>(
    node: &'a Node,
    places: &'a [Place],
) -> impl Iterator<Item = (&'a Place, Held)> {
    (node.children.iter()).map(|c| {
        let held = match (c.children.is_empty(), c.has_children) {
            (false, _) => Held::Read,
            (true, true) => Held::Plus,
            (true, false) => Held::Bare,
        };
        (&places[c.id as usize], held)
    })
}

/// The children of the places a walk fills ([`to_fill`]), read ahead for [`follow_with`].
pub type Chain = Vec<(Place, Kids)>;

/// A node's children as [`read_kids`] read them: label, place, whether the child opens (`None`
/// for one the node already held, which keeps its own; a held child not yet read takes a `Some`)
/// and its own icon.
pub type Kids = Vec<(String, Place, Option<bool>, Own)>;

/// The file system half of [`fill`]: `place`'s children with their own icons (icon files decoded
/// at `art`, logical px and scale), their icons among `specials` or a drive's kind's, and whether
/// each child holds a folder. Of the children the node holds (`held`, from [`held_children`]), a
/// read one keeps its +, a local drive is read for one, so it gains and loses its + with its
/// folders, and any other mount point without one stays bare unread ([`opens`]). A host reads
/// them off its loop for [`follow_with`].
pub fn read_kids(
    place: &Place,
    inp: &Inputs,
    held: &[(&Place, Held)],
    art: (i32, i32),
    specials: &[(PathBuf, &str)],
) -> Kids {
    let mut kids: Vec<(String, Place, Option<DriveKind>)> = Vec::new();
    match place {
        Place::Computer => {
            let rows = place::computer_tree_children(&list(
                &Place::Computer,
                &reprisefs::apps::MimeDb::empty(),
                inp.show_hidden,
                place::Devices {
                    drives: inp.drives,
                    volumes: inp.volumes,
                    shares: inp.shares,
                    portable: inp.portable,
                    opened: &[],
                },
            ));
            kids.extend(rows);
        }
        Place::RecycleBin | Place::Network(_) => {}
        Place::Archive(file, inner) => {
            // The listing is in hand, so each folder's + is known without a read.
            let entries = archive_entries(file, inp).unwrap_or_default();
            let holders = archive_holders(&entries, inner, inp.show_hidden);
            let read: HashSet<&Place> = (held.iter())
                .filter(|(_, h)| *h == Held::Read)
                .map(|(p, _)| *p)
                .collect();
            return (archive_subfolders(&entries, inner, inp.show_hidden))
                .map(|(name, inner)| {
                    let opens = holders.contains(&inner);
                    let p = Place::Archive(file.clone(), inner);
                    let opens = (!read.contains(&p)).then_some(opens);
                    let own = Own::read(&p, inp, art, specials);
                    (name, p, opens, own)
                })
                .collect();
        }
        _ => kids.extend(
            subfolders(place, inp)
                .into_iter()
                .map(|(n, p)| (n, p, None)),
        ),
    }
    let held: HashMap<&Place, Held> = held.iter().copied().collect();
    let table = std::cell::OnceCell::new();
    let local_drive = |dir: &Path| {
        let table = table.get_or_init(|| {
            reprisefs::places::mount_devices(
                &std::fs::read("/proc/self/mounts").unwrap_or_default(),
            )
        });
        local_mount(dir, inp.drives, table)
    };
    kids.into_iter()
        .map(|(label, p, drive)| {
            let opens = match (held.get(&p), p.path()) {
                (Some(Held::Read), _) => None,
                (Some(_), Some(dir)) if mounted(&dir, inp) && local_drive(&dir) => {
                    Some(has_subfolder(&dir, inp))
                }
                (Some(Held::Bare), Some(dir)) if mounted(&dir, inp) => Some(false),
                _ => Some(opens(&p, inp)),
            };
            let own = match drive {
                Some(k) => Own::Named(vec![k.icon().to_string()]),
                None => Own::read(&p, inp, art, specials),
            };
            (label, p, opens, own)
        })
        .collect()
}

/// Whether `p`'s node shows a +. A drive's or other mount point's is shown unread: one that never
/// answers would hold up its siblings, and opening an empty one drops the +. A reread of its
/// parent reads it only when it is a local drive ([`read_kids`]). A phone not mounted holds
/// nothing until it mounts.
fn opens(p: &Place, inp: &Inputs) -> bool {
    *p != Place::RecycleBin
        && !matches!(p, Place::Network(_) | Place::Device { .. })
        && p.path()
            .is_none_or(|dir| mounted(&dir, inp) || has_subfolder(&dir, inp))
}

fn mounted(dir: &Path, inp: &Inputs) -> bool {
    inp.drive_mounts.iter().any(|m| m.as_path() == dir) || reprisefs::listing::is_mount_root(dir)
}

/// Whether `dir` is where a block device on a local file system is mounted, which a read never
/// leaves waiting on a server. `table` is [`reprisefs::places::mount_devices`] of the mount table:
/// the device it gives `dir` last decides, so a second mount of a drive (a btrfs subvolume) is
/// local and a server mounted over a drive's folder is not. `drives` decides alone for a folder
/// the table does not hold.
fn local_mount(
    dir: &Path,
    drives: &[reprisefs::places::Drive],
    table: &[(PathBuf, String)],
) -> bool {
    let device = table
        .iter()
        .rfind(|(m, _)| m == dir)
        .map(|(_, device)| device);
    (drives.iter()).any(|d| {
        device.map_or(d.mount == dir, |device| *device == d.device)
            && d.device.starts_with("/dev/")
            && !server_device(&d.device)
            && !reprisefs::places::unlisted_fs(&d.fs)
    })
}

/// Whether block device `device` is served over the network (Ceph's rbd, nbd), so a read can wait
/// on a server.
fn server_device(device: &str) -> bool {
    ["/dev/rbd", "/dev/nbd"]
        .iter()
        .any(|p| device.starts_with(p))
}

/// Folder `from` was renamed or moved to `to`: each node standing for it or a place under it
/// stands for the place there now ([`Place::renamed`]), so a refill of its parent keeps it, open
/// or not, with what it holds. The Desktop's Documents node stays Documents. True when a node did.
pub fn follow_rename(places: &mut Places, from: &Path, to: &Path) -> bool {
    let mut moved = false;
    for p in places.at.iter_mut().filter(|p| **p != Place::Documents) {
        if let Some(there) = p.renamed(from, to) {
            *p = there;
            moved = true;
        }
    }
    places.mounts = (std::mem::take(&mut places.mounts).into_iter())
        .map(|p| p.renamed(from, to).unwrap_or(p))
        .collect();
    moved
}

/// [`fill`] with the node's children already read: true when one wears its own or a
/// special-folder icon, which a new scale reads again.
pub fn fill_with(
    tree: &mut TreeView,
    places: &mut Places,
    path: Vec<usize>,
    kids: Kids,
    inp: &Inputs,
    icons: &mut IconCache,
) -> bool {
    let mut kids = kids;
    if places.targets_only {
        kids.retain(|(_, p, ..)| {
            !matches!(
                p,
                Place::RecycleBin | Place::Network(_) | Place::Archive(..)
            )
        });
    }
    let art = (kids.iter()).any(|(.., own)| matches!(own, Own::File(Some(_)) | Own::Named(_)));
    let mut old: Vec<Option<Node>> = tree
        .node_mut(&path)
        .map(|n| {
            std::mem::take(&mut n.children)
                .into_iter()
                .map(Some)
                .collect()
        })
        .unwrap_or_default();
    let was: Vec<Option<usize>> = {
        let mut at: HashMap<&Place, usize> = HashMap::with_capacity(old.len());
        for (i, n) in old.iter().enumerate() {
            if let Some(n) = n {
                at.entry(&places[n.id as usize]).or_insert(i);
            }
        }
        kids.iter().map(|(_, p, ..)| at.get(p).copied()).collect()
    };
    for (_, p, _, own) in &kids {
        match own {
            Own::Mount => places.mounts.insert(p.clone()),
            Own::Unread => false,
            _ => places.mounts.remove(p),
        };
    }
    let nodes: Vec<Node> = kids
        .into_iter()
        .zip(&was)
        .map(
            |((label, p, opened, own), was)| match was.and_then(|i| old[i].take()) {
                Some(n) => {
                    let (icon, open_icon) = wear(places, &p, &own, icons);
                    // An equal place may carry a new name (a renamed device).
                    places[n.id as usize] = p;
                    let has_children = match opened {
                        Some(opens) if n.children.is_empty() => opens,
                        _ => n.has_children,
                    };
                    Node {
                        label,
                        icon,
                        open_icon,
                        has_children,
                        ..n
                    }
                }
                None => {
                    let expandable = opened.unwrap_or_else(|| opens(&p, inp));
                    tree_node(places, &label, p, expandable, &own, icons)
                }
            },
        )
        .collect();
    let depth = path.len();
    if let Some(sel) = tree.selected.as_mut()
        && sel.len() > depth
        && sel.starts_with(&path)
    {
        match was.iter().position(|&w| w == Some(sel[depth])) {
            Some(i) => sel[depth] = i,
            None => sel.truncate(depth),
        }
    }
    // A rename box follows its node, and closes with it.
    if let Some((at, _)) = tree.edit.as_mut()
        && at.len() > depth
        && at.starts_with(&path)
    {
        match was.iter().position(|&w| w == Some(at[depth])) {
            Some(i) => at[depth] = i,
            None => tree.edit = None,
        }
    }
    if let Some(node) = tree.node_mut(&path) {
        node.has_children = !nodes.is_empty();
        if nodes.is_empty() {
            node.expanded = false;
        }
        node.children = nodes;
    }
    compact(tree, places);
    art
}

/// `places` is indexed by `Node::id` and [`tree_node`] hands out a fresh id per node, so repeated
/// expanding and collapsing would grow it forever. Renumber the live nodes after every fill: the
/// ids are the tree's own and nothing outside it holds one (the selection is a path, not an id).
fn compact(tree: &mut TreeView, places: &mut Places) {
    fn walk(nodes: &mut [Node], old: &[Place], out: &mut Vec<Place>) {
        for n in nodes {
            // A group heading stands for no place and keeps its id.
            if let Some(place) = old.get(n.id as usize) {
                out.push(place.clone());
                n.id = (out.len() - 1) as u64;
            }
            walk(&mut n.children, old, out);
        }
    }
    let old = std::mem::take(&mut places.at);
    let mut roots = std::mem::take(&mut tree.roots);
    let mut fresh = Vec::with_capacity(old.len());
    walk(&mut roots, &old, &mut fresh);
    tree.roots = roots;
    places.at = fresh;
    let live: HashSet<&Place> = places.at.iter().collect();
    places.waiting.retain(|p, _| live.contains(p));
    places.mounts.retain(|p| live.contains(p));
}

/// The nodes holding children, each path with its place, each before the nodes under it.
pub fn filled(tree: &TreeView, places: &[Place]) -> Vec<(Vec<usize>, Place)> {
    fn walk(
        nodes: &[Node],
        places: &[Place],
        path: &mut Vec<usize>,
        out: &mut Vec<(Vec<usize>, Place)>,
    ) {
        for (i, n) in nodes.iter().enumerate() {
            if n.children.is_empty() {
                continue;
            }
            path.push(i);
            if let Some(p) = places.get(n.id as usize) {
                out.push((path.clone(), p.clone()));
            }
            walk(&n.children, places, path, out);
            path.pop();
        }
    }
    let mut out = Vec::new();
    walk(&tree.roots, places, &mut Vec::new(), &mut out);
    out
}

/// The folders of the expanded nodes shown, each once: what a watch on the open tree covers. A
/// node under a collapsed one is not shown, so not watched.
pub fn expanded_dirs(tree: &TreeView, places: &[Place]) -> Vec<PathBuf> {
    fn walk(nodes: &[Node], places: &[Place], out: &mut Vec<PathBuf>) {
        for n in nodes.iter().filter(|n| n.expanded) {
            let place = places.get(n.id as usize);
            if let Some(dir) = place
                .filter(|p| **p != Place::RecycleBin)
                .and_then(Place::path)
            {
                out.push(dir);
            }
            walk(&n.children, places, out);
        }
    }
    let mut out = Vec::new();
    walk(&tree.roots, places, &mut out);
    out.sort();
    out.dedup();
    out
}

/// Every node the tree holds for `place`: Home has one under the Desktop and one under Computer.
pub fn paths_of(tree: &TreeView, places: &[Place], place: &Place) -> Vec<Vec<usize>> {
    fn walk(
        nodes: &[Node],
        places: &[Place],
        place: &Place,
        path: &mut Vec<usize>,
        out: &mut Vec<Vec<usize>>,
    ) {
        for (i, n) in nodes.iter().enumerate() {
            path.push(i);
            if places.get(n.id as usize) == Some(place) {
                out.push(path.clone());
            }
            walk(&n.children, places, place, path, out);
            path.pop();
        }
    }
    let mut out = Vec::new();
    walk(&tree.roots, places, place, &mut Vec::new(), &mut out);
    out
}

/// The node a read begun at `at` for `place` lands on: `at` while it still stands for `place`,
/// else the node for `place` a fill above moved it to. A fill never moves a node to another
/// depth, so of two nodes for one place (Home under the Desktop and under Computer) the one at
/// `at`'s depth wins, then the one sharing the most of `at`'s path, then the one nearest `at`'s
/// last index.
pub fn landing(
    tree: &TreeView,
    places: &[Place],
    place: &Place,
    at: &[usize],
) -> Option<Vec<usize>> {
    if place_of(tree, places, at).as_ref() == Some(place) {
        return Some(at.to_vec());
    }
    let shared = |p: &[usize]| p.iter().zip(at).take_while(|(a, b)| a == b).count();
    let near = |p: &[usize]| (p.last().zip(at.last())).map_or(usize::MAX, |(a, b)| a.abs_diff(*b));
    (paths_of(tree, places, place).into_iter())
        .min_by_key(|p| (p.len() != at.len(), std::cmp::Reverse(shared(p)), near(p)))
}

/// A node's children still being read off the loop: the node's place and its path when the read
/// began, and whether a change since reads it again once this lands.
pub struct Fill {
    pub place: Place,
    pub at: Vec<usize>,
    pub job: Job<Kids>,
    pub again: bool,
    /// A listing's read of the node on its way: moot once that listing lands with the node read.
    pub listing: bool,
}

impl Fill {
    pub fn new(place: Place, at: Vec<usize>, job: Job<Kids>) -> Fill {
        Fill {
            place,
            at,
            job,
            again: false,
            listing: false,
        }
    }

    pub fn is(&self, place: &Place, at: &[usize]) -> bool {
        self.place == *place && self.at == at
    }
}

/// The place of the node at `path`; `None` for a group heading ([`build_nav`]'s Favorites).
pub fn place_of(tree: &TreeView, places: &[Place], path: &[usize]) -> Option<Place> {
    tree.node(path)
        .and_then(|n| places.get(n.id as usize).cloned())
}

/// A place's subfolders for the tree: the folders the view lists, minus any child that is another
/// drive's mount point (it belongs under Computer), then its compressed folders. A compressed
/// folder's are the folders its archive lists.
pub(crate) fn subfolders(place: &Place, inp: &Inputs) -> Vec<(String, Place)> {
    let tree_subfolders = |listed| {
        place::tree_subfolders(&listed, inp.drive_mounts, |it| {
            inp.archives.is_some_and(|a| a.opens(&it.name))
        })
    };
    match place {
        Place::Archive(file, inner) => {
            let Some(entries) = archive_entries(file, inp) else {
                return Vec::new();
            };
            archive_subfolders(&entries, inner, inp.show_hidden)
                .map(|(name, inner)| (name, Place::Archive(file.clone(), inner)))
                .collect()
        }
        Place::Desktop => {
            let globs = reprisefs::apps::MimeDb::empty();
            let mut kids = tree_subfolders(place::desktop_listing(None, &globs, inp.show_hidden));
            kids.extend(
                place
                    .path()
                    .map(|d| folder_subfolders(&d, inp))
                    .unwrap_or_default(),
            );
            kids
        }
        Place::Folder(_) | Place::Home | Place::Documents => {
            (place.path()).map_or_else(Vec::new, |d| folder_subfolders(&d, inp))
        }
        _ => tree_subfolders(list(
            place,
            &reprisefs::apps::MimeDb::empty(),
            inp.show_hidden,
            place::Devices {
                drives: inp.drives,
                volumes: inp.volumes,
                shares: inp.shares,
                portable: &[],
                opened: &[],
            },
        )),
    }
}

/// [`subfolders`] of the folder `dir`, from its entries' own types: an entry is stat'd only when
/// the file system gives no type, and none is opened or followed, so a link to a folder is left
/// out as the view's shortcut. Folders come first, then compressed folders, each in the view's
/// name order.
fn folder_subfolders(dir: &std::path::Path, inp: &Inputs) -> Vec<(String, Place)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let listed = hidden_listed(dir, inp);
    let mut kids: Vec<(bool, String, Place)> = (rd.flatten())
        .filter_map(|e| {
            let zip = tree_child(&e, &listed, inp)?;
            let (name, path) = (e.file_name().to_string_lossy().into_owned(), e.path());
            let place = match zip {
                true => Place::Archive(path, PathBuf::new()),
                false => Place::from_path(&path),
            };
            Some((zip, name, place))
        })
        .collect();
    kids.sort_by_cached_key(|(zip, name, _)| (*zip, reprisekit::names::natural_key(name)));
    kids.into_iter().map(|(_, n, p)| (n, p)).collect()
}

/// The names `dir`'s listing hides, unread when hidden files are shown.
fn hidden_listed(dir: &std::path::Path, inp: &Inputs) -> reprisefs::hidden::Listed {
    match inp.show_hidden {
        true => reprisefs::hidden::Listed::default(),
        false => reprisefs::hidden::Listed::read(dir),
    }
}

/// Whether the tree shows `e` under its folder: Some(false) for a folder the listing keeps (a
/// hidden one only with hidden files shown) that is not another drive's mount point, Some(true)
/// for a compressed folder. A symlink is a shortcut, which the tree leaves out.
fn tree_child(
    e: &std::fs::DirEntry,
    listed: &reprisefs::hidden::Listed,
    inp: &Inputs,
) -> Option<bool> {
    if !inp.show_hidden && listed.hides(&e.file_name()) {
        return None;
    }
    let kind = e.file_type().ok()?;
    if kind.is_dir() {
        return (!inp.drive_mounts.contains(&e.path())).then_some(false);
    }
    let zip =
        kind.is_file() && (inp.archives).is_some_and(|a| a.opens(&e.file_name().to_string_lossy()));
    zip.then_some(true)
}

fn archive_entries(
    file: &std::path::Path,
    inp: &Inputs,
) -> Option<Arc<Vec<reprisefs::archive::Entry>>> {
    inp.archives?.listings.entries_beside(file).ok()
}

/// The folders an archive holds in its folder `inner`, by name and path inside it.
fn archive_subfolders<'a>(
    entries: &'a [reprisefs::archive::Entry],
    inner: &'a std::path::Path,
    show_hidden: bool,
) -> impl Iterator<Item = (String, PathBuf)> + 'a {
    (reprisefs::archive::children(entries, inner).into_iter())
        .filter(|c| c.kind == reprisefs::archive::Kind::Folder)
        .map(|c| (c.name.to_string_lossy().into_owned(), inner.join(&c.name)))
        .filter(move |(name, _)| show_hidden || !name.starts_with('.'))
}

/// The folders an archive holds in its folder `inner` that hold a folder the tree shows, by path
/// inside it, from one pass over `entries`.
fn archive_holders(
    entries: &[reprisefs::archive::Entry],
    inner: &std::path::Path,
    show_hidden: bool,
) -> HashSet<PathBuf> {
    use std::path::Component::Normal;
    (entries.iter())
        .filter_map(|e| {
            let mut steps = e.path.strip_prefix(inner).ok()?.components();
            let (Some(Normal(name)), Some(Normal(sub))) = (steps.next(), steps.next()) else {
                return None;
            };
            let folder = steps.next().is_some() || e.kind == reprisefs::archive::Kind::Folder;
            let shown = show_hidden || !sub.as_encoded_bytes().starts_with(b".");
            (folder && shown).then(|| inner.join(name))
        })
        .collect()
}

/// [`subfolders`] each with its own or special-folder icon, read as the tree's nodes are, icon
/// files decoded at `world`'s menu size: a breadcrumb chevron's menu rows.
pub(crate) fn subfolders_worn(place: &Place, world: &World) -> Vec<(String, Place, Own)> {
    let inp = world.inputs();
    let art = (world.px, world.scale);
    (subfolders(place, &inp).into_iter())
        .map(|(name, p)| {
            let own = Own::read(&p, &inp, art, &world.specials);
            (name, p, own)
        })
        .collect()
}

/// Whether `dir` holds a child the tree would show under it ([`tree_child`]). The read stops at
/// the first.
fn has_subfolder(dir: &std::path::Path, inp: &Inputs) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    let listed = hidden_listed(dir, inp);
    rd.flatten().any(|e| tree_child(&e, &listed, inp).is_some())
}

/// The places a walk down the tree to `place` passes: [`Place::nav_chain_in`] in the navigation
/// pane, else [`Place::chain_in`].
pub(crate) fn chain(tree: &TreeView, place: &Place, mounts: &[PathBuf]) -> Vec<Place> {
    match tree.style {
        treeview::Style::Nav => place.nav_chain_in(mounts),
        _ => place.chain_in(mounts),
    }
}

/// The path of the node standing for `place`, without expanding or filling anything: the [`chain`]
/// matched against the nodes already held. `None` when the tree has not been walked that far.
pub fn path_of(
    tree: &TreeView,
    places: &[Place],
    place: &Place,
    mounts: &[PathBuf],
) -> Option<Vec<usize>> {
    let chain = chain(tree, place, mounts);
    let (mut path, k) = start(tree, places, &chain)?;
    for want in &chain[k + 1..] {
        let i = child_index(tree, places, &path, want)?;
        path.push(i);
    }
    Some(path)
}

/// Where a walk down `chain` starts: the node standing for the last place of `chain` that a root
/// stands for, or a child of a group heading ([`build_nav`]'s Favorites), and that can hold the
/// rest of the chain. Its path, and that place's index in `chain`.
fn start(tree: &TreeView, places: &[Place], chain: &[Place]) -> Option<(Vec<usize>, usize)> {
    let at = |n: &Node| places.get(n.id as usize);
    let mut starts: Vec<(Vec<usize>, &Place)> = Vec::new();
    for (i, root) in tree.roots.iter().enumerate() {
        match at(root) {
            Some(p) => starts.push((vec![i], p)),
            None => starts.extend(
                (root.children.iter().enumerate()).filter_map(|(j, n)| Some((vec![i, j], at(n)?))),
            ),
        }
    }
    let holds = |path: &[usize], k: usize| {
        k + 1 == chain.len() || tree.node(path).is_some_and(|n| n.has_children)
    };
    chain.iter().enumerate().rev().find_map(|(k, want)| {
        (starts.iter())
            .find(|(path, p)| *p == want && holds(path, k))
            .map(|(path, _)| (path.clone(), k))
    })
}

/// The index under `path` (among the roots for an empty one) of the node standing for `want`;
/// `None` if no node does.
fn child_index(tree: &TreeView, places: &[Place], path: &[usize], want: &Place) -> Option<usize> {
    let level = if path.is_empty() {
        &tree.roots
    } else {
        &tree.node(path)?.children
    };
    level
        .iter()
        .position(|n| places.get(n.id as usize) == Some(want))
}

/// The nodes to read again, each with its place, once a folder renamed, made or deleted in the
/// view changed `place`'s subfolders: each opened node (with children, or read empty) standing for
/// `place`. An unopened one fills correctly when opened, so its parent is read instead, which asks
/// for its + again.
pub fn refill_paths(tree: &TreeView, places: &[Place], place: &Place) -> Vec<(Vec<usize>, Place)> {
    let mut out: Vec<(Vec<usize>, Place)> = Vec::new();
    for path in paths_of(tree, places, place) {
        let unopened = tree
            .node(&path)
            .is_some_and(|n| n.children.is_empty() && n.has_children);
        let at = match path.split_last() {
            Some((_, parent)) if unopened => parent.to_vec(),
            _ => path,
        };
        if at.is_empty() || out.iter().any(|(p, _)| *p == at) {
            continue;
        }
        if let Some(of) = place_of(tree, places, &at) {
            out.push((at, of));
        }
    }
    out
}

/// The places whose nodes [`follow_with`] fills on its way to `place`: from the first one not yet
/// read, every place left on the chain.
pub fn to_fill(tree: &TreeView, places: &[Place], place: &Place, mounts: &[PathBuf]) -> Vec<Place> {
    let chain = chain(tree, place, mounts);
    let Some((mut path, first)) = start(tree, places, &chain) else {
        return Vec::new();
    };
    for (k, want) in chain.iter().enumerate().skip(first) {
        if k > first {
            let Some(i) = child_index(tree, places, &path, want) else {
                break;
            };
            path.push(i);
        }
        if tree
            .node(&path)
            .is_some_and(|n| n.has_children && n.children.is_empty())
        {
            return chain[k..].to_vec();
        }
    }
    Vec::new()
}

/// Walk the tree down to `place`, expanding and filling what it takes, and select it; with no node
/// to start from, nothing is selected. A selected node standing for `place`, or its ancestor that
/// does, is opened and selected instead.
/// The [`chain`] is over the cached mounts, so a folder is reached through Computer and the drive
/// whose mount owns it. The caller scrolls the selection into view.
/// A node whose place `read` holds ([`read_kids`] of it) fills from there; any other is read here.
/// Gives the places filled, each with [`fill_with`]'s answer.
pub fn follow_with(
    tree: &mut TreeView,
    places: &mut Places,
    place: &Place,
    inp: &Inputs,
    icons: &mut IconCache,
    read: Chain,
) -> Vec<(Place, bool)> {
    walk(tree, places, place, inp, icons, read, true).0
}

/// [`follow_with`] that reads nothing here: the walk stops at the first node to fill that `read`
/// does not hold, selects it unfilled, and gives its path beside the places filled.
pub fn follow_read(
    tree: &mut TreeView,
    places: &mut Places,
    place: &Place,
    inp: &Inputs,
    icons: &mut IconCache,
    read: Chain,
) -> (Vec<(Place, bool)>, Option<Vec<usize>>) {
    walk(tree, places, place, inp, icons, read, false)
}

fn walk(
    tree: &mut TreeView,
    places: &mut Places,
    place: &Place,
    inp: &Inputs,
    icons: &mut IconCache,
    mut read: Chain,
    read_here: bool,
) -> (Vec<(Place, bool)>, Option<Vec<usize>>) {
    let mut filled = Vec::new();
    let mut unread = None;
    // False when the walk stops at `path`, unread.
    let mut open = |tree: &mut TreeView, places: &mut Places, path: &[usize], want: &Place| {
        let empty = tree
            .node(path)
            .is_some_and(|n| n.has_children && n.children.is_empty());
        let kids = (read.iter().position(|(p, _)| p == want))
            .filter(|_| empty)
            .map(|k| read.swap_remove(k).1);
        if empty && kids.is_none() && !read_here {
            unread = Some(path.to_vec());
            return false;
        }
        if let Some(n) = tree.node_mut(path).filter(|n| n.has_children) {
            n.expanded = true;
        }
        if empty {
            let art = match kids {
                Some(kids) => fill_with(tree, places, path.to_vec(), kids, inp, icons),
                None => fill(tree, places, path.to_vec(), inp, icons),
            };
            filled.push((want.clone(), art));
        }
        true
    };
    // Of two nodes for one place (Home under the Desktop and under Computer), the one picked or
    // picked below stays; the walk would take the Desktop's.
    let picked = (tree.selected.clone()).and_then(|sel| {
        (1..=sel.len())
            .rev()
            .find(|&n| place_of(tree, places, &sel[..n]).as_ref() == Some(place))
            .map(|n| sel[..n].to_vec())
    });
    if let Some(path) = picked {
        open(tree, places, &path, place);
        tree.selected = Some(path);
        return (filled, unread);
    }
    let chain = chain(tree, place, inp.drive_mounts);
    let Some((mut path, first)) = start(tree, places, &chain) else {
        tree.selected = None;
        return (filled, unread);
    };
    for (k, want) in chain.iter().enumerate().skip(first) {
        if k > first {
            let Some(i) = child_index(tree, places, &path, want) else {
                break;
            };
            path.push(i);
        }
        if !open(tree, places, &path, want) {
            break;
        }
    }
    if !path.is_empty() {
        tree.selected = Some(path);
    }
    (filled, unread)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisefs::places::Drive;
    use reprisefs::udisks::Snapshot;

    #[test]
    fn a_drive_shows_a_plus_unread_and_a_folder_only_with_a_subfolder() {
        let t = tempfile::tempdir().expect("a temp dir");
        let (drive, folder) = (t.path().join("gone/DEAD"), t.path().join("empty"));
        std::fs::create_dir(&folder).expect("mkdir empty");
        let volumes = Snapshot::default();
        let mounts = [drive.clone()];
        let inp = Inputs {
            show_hidden: false,
            drives: &[],
            volumes: &volumes,
            shares: &[],
            drive_mounts: &mounts,
            portable: &[],
            archives: None,
        };
        assert!(opens(&Place::Folder(drive), &inp), "a drive is not read");
        assert!(!opens(&Place::Folder(folder.clone()), &inp));
        std::fs::create_dir(folder.join("sub")).expect("mkdir sub");
        assert!(opens(&Place::Folder(folder), &inp));
    }

    #[test]
    fn cheap_subfolders_match_the_view_and_open_no_file() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().expect("a temp dir");
        let dir = t.path();
        for d in [
            "beta", "Alpha", "alpha 10", "alpha 9", ".dot", "listed", "mount",
        ] {
            std::fs::create_dir(dir.join(d)).expect("mkdir");
        }
        std::fs::write(dir.join(".hidden"), "listed\n").expect("write .hidden");
        std::os::unix::fs::symlink(dir.join("beta"), dir.join("link")).expect("symlink");
        for f in ["b.zip", "a.zip", ".c.zip", "notes.txt"] {
            std::fs::write(dir.join(f), "").expect("write");
        }
        let made = std::process::Command::new("mkfifo")
            .arg(dir.join("pipe"))
            .status();
        assert!(made.is_ok_and(|s| s.success()), "mkfifo pipe");
        let prog = dir.join("prog");
        std::fs::write(&prog, "#!/bin/sh\n").expect("write prog");
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let launcher = "[Desktop Entry]\nType=Application\nName=App\nExec=true\n";
        std::fs::write(dir.join("app.desktop"), launcher).expect("write app.desktop");
        let mut opens = inotify::Inotify::init().expect("inotify");
        (opens.watches())
            .add(dir, inotify::WatchMask::OPEN)
            .expect("watch");
        let volumes = Snapshot::default();
        let globs = reprisefs::apps::MimeDb::parse(["50:application/zip:*.zip\n"]);
        let listings = reprisefs::archive::Listings::default();
        let mounts = [dir.join("mount")];
        for show_hidden in [false, true] {
            let inp = Inputs {
                show_hidden,
                drives: &[],
                volumes: &volumes,
                shares: &[],
                drive_mounts: &mounts,
                portable: &[],
                archives: Some(Archives {
                    globs: &globs,
                    listings: &listings,
                }),
            };
            let place = Place::Folder(dir.to_path_buf());
            let cheap = subfolders(&place, &inp);
            let mut buf = [0; 4096];
            let opened: Vec<_> = match opens.read_events(&mut buf) {
                Ok(events) => events
                    .filter_map(|e| e.name.map(|n| n.to_owned()))
                    .collect(),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Vec::new(),
                Err(e) => panic!("inotify read: {e}"),
            };
            let hidden = std::ffi::OsStr::new(".hidden");
            assert!(
                opened.iter().all(|n| n == hidden),
                "only .hidden is opened, hidden files shown: {show_hidden}: {opened:?}"
            );
            let view = list(
                &place,
                &reprisefs::apps::MimeDb::empty(),
                show_hidden,
                place::Devices {
                    drives: &[],
                    volumes: &volumes,
                    shares: &[],
                    portable: &[],
                    opened: &[],
                },
            );
            let from_view = place::tree_subfolders(&view, &mounts, |it| {
                compressed_name(&globs, it.name.as_ref())
            });
            while opens.read_events(&mut buf).is_ok_and(|e| e.count() > 0) {}
            assert_eq!(cheap, from_view, "hidden files shown: {show_hidden}");
            let names: Vec<&str> = cheap.iter().map(|(n, _)| n.as_str()).collect();
            let want: &[&str] = match show_hidden {
                false => &["Alpha", "alpha 9", "alpha 10", "beta", "a.zip", "b.zip"],
                true => &[
                    ".dot", "Alpha", "alpha 9", "alpha 10", "beta", "listed", ".c.zip", "a.zip",
                    "b.zip",
                ],
            };
            assert_eq!(names, want);
        }
    }

    /// A late read of Desktop > Home begun at [0, 1] after a Desktop row came in above Home: of
    /// the Desktop's Home at [0, 2] and Computer's at [0, 1, 0], it lands on the Desktop's, at
    /// its own depth.
    #[test]
    fn a_late_read_lands_on_the_twin_at_its_own_depth() {
        let node = |id: u64, children: Vec<Node>| Node {
            id,
            has_children: true,
            expanded: !children.is_empty(),
            children,
            ..Node::new("", true)
        };
        let places = vec![
            Place::Desktop,
            Place::Documents,
            Place::Computer,
            Place::Home,
            Place::Folder("/x".into()),
            Place::Home,
        ];
        let desktop = node(
            0,
            vec![
                node(4, Vec::new()),
                node(2, vec![node(3, Vec::new())]),
                node(5, Vec::new()),
            ],
        );
        let tree = TreeView::new(vec![desktop], treeview::Style::Explorer);
        assert_eq!(
            paths_of(&tree, &places, &Place::Home),
            [vec![0, 1, 0], vec![0, 2]]
        );
        assert_eq!(
            landing(&tree, &places, &Place::Home, &[0, 1]),
            Some(vec![0, 2])
        );
        assert_eq!(
            landing(&tree, &places, &Place::Home, &[0, 1, 3]),
            Some(vec![0, 1, 0]),
            "Computer's Home, moved up under Computer"
        );
    }

    #[test]
    fn a_favorite_special_folder_wears_its_icon_or_its_own_and_a_rescale_keeps_the_special() {
        let png = |argb: u32| {
            let mut c = Canvas::new(16, 16);
            c.pixels.fill(argb);
            reprisekit::raster::to_png(&c)
        };
        let root = tempfile::tempdir().expect("a temp theme root");
        let dir = root.path().join("t/16x16/places");
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join("folder-download.png"), png(0xff20_8040)).expect("write");
        let index = "[Icon Theme]\nName=t\nDirectories=16x16/places\n\n[16x16/places]\nSize=16\nType=Fixed\n";
        std::fs::write(root.path().join("t/index.theme"), index).expect("write");
        let home = tempfile::tempdir().expect("a temp home");
        let [downloads, documents, projects] =
            ["Downloads", "Documents", "Projects"].map(|d| home.path().join(d));
        for d in [&downloads, &documents, &projects] {
            std::fs::create_dir(d).expect("mkdir");
        }
        let own = home.path().join("own.png");
        std::fs::write(&own, png(0xff40_5060)).expect("write");
        let entry = format!("[Desktop Entry]\nIcon={}\n", own.display());
        std::fs::write(documents.join(".directory"), entry).expect("write");
        let specials = [
            (downloads.clone(), "folder-download"),
            (documents.clone(), "folder-documents"),
        ];
        let volumes = Snapshot::default();
        let inp = Inputs {
            show_hidden: true,
            drives: &[],
            volumes: &volumes,
            shares: &[],
            drive_mounts: &[],
            portable: &[],
            archives: None,
        };
        let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load(
            "t",
            &[root.path().to_path_buf()],
        ));
        let mut places = Places {
            px: 16,
            ..Places::default()
        };
        let mut tree = TreeView::new(Vec::new(), treeview::Style::Nav);
        let favorites = [downloads, documents, projects]
            .map(|d| (String::new(), Place::Folder(d)))
            .to_vec();
        build_nav(
            &mut tree,
            &mut places,
            &mut icons,
            favorites,
            Vec::new(),
            &inp,
            (16, 1),
            &specials,
        );
        let worn = |tree: &TreeView, i: usize| {
            let n = &tree.roots[0].children[i];
            n.icon.as_ref().map(|c| c.get(8, 8))
        };
        assert_eq!(
            worn(&tree, 0),
            Some(0xff20_8040),
            "Downloads wears folder-download"
        );
        assert_eq!(
            worn(&tree, 1),
            Some(0xff40_5060),
            "a folder's own icon wins"
        );
        let plain = reprisekit::art::standin::draw(&["folder"], 16, 1).get(8, 8);
        assert_eq!(worn(&tree, 2), Some(plain), "a plain folder");
        refetch_icons(&mut tree, &mut places, &mut icons, &inp, (16, 1), &specials);
        assert_eq!(
            worn(&tree, 0),
            Some(0xff20_8040),
            "a rescale keeps the special icon"
        );
        assert_eq!(worn(&tree, 1), Some(0xff40_5060), "and a folder's own");
    }

    #[test]
    fn computers_drives_wear_drive_icons() {
        let drive = |mount: &str, device: &str, removable| Drive {
            mount: PathBuf::from(mount),
            device: device.into(),
            fs: "ext4".into(),
            label: None,
            removable,
            optical: false,
            total: 1,
            free: 1,
            used: 0,
            twin: false,
        };
        let drives = [
            drive("/", "/dev/sda1", false),
            drive("/run/media/u/STICK", "/dev/sdb1", true),
        ];
        let volumes = Snapshot::default();
        let mounts = drives.each_ref().map(|d| d.mount.clone());
        let inp = Inputs {
            show_hidden: false,
            drives: &drives,
            volumes: &volumes,
            shares: &[],
            drive_mounts: &mounts,
            portable: &[],
            archives: None,
        };
        let worn: Vec<Vec<String>> = read_kids(&Place::Computer, &inp, &[], (16, 1), &[])
            .into_iter()
            .filter(|(_, p, ..)| *p != Place::Home)
            .map(|(.., own)| match own {
                Own::Named(names) => names,
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(worn, [["drive-harddisk"], ["drive-removable-media"]]);
    }

    /// The + of `dir`'s node under Computer: unread, after opening it empty, after a reread of
    /// Computer, after a reread once `dir` holds a folder, and after one once that folder is gone.
    fn plus_through_an_empty_open(inp: &Inputs, dir: &Path) -> [Option<bool>; 5] {
        let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
        let mut tree = TreeView::default();
        let mut places = Places::default();
        build(&mut tree, &mut places, &mut icons);
        fill(&mut tree, &mut places, vec![0], inp, &mut icons);
        let computer =
            path_of(&tree, &places, &Place::Computer, inp.drive_mounts).expect("Computer's node");
        fill(&mut tree, &mut places, computer.clone(), inp, &mut icons);
        let here = Place::Folder(dir.to_path_buf());
        let plus = |tree: &TreeView, places: &Places| {
            let at = child_index(tree, places, &computer, &here)?;
            tree.node(&[computer.as_slice(), &[at]].concat())
                .map(|n| n.has_children)
        };
        let unread = plus(&tree, &places);
        let at = child_index(&tree, &places, &computer, &here).expect("the mount's node");
        let node = [computer.as_slice(), &[at]].concat();
        fill(&mut tree, &mut places, node, inp, &mut icons);
        let opened = plus(&tree, &places);
        fill(&mut tree, &mut places, computer.clone(), inp, &mut icons);
        let reread = plus(&tree, &places);
        std::fs::create_dir(dir.join("new")).expect("a folder in the mount");
        fill(&mut tree, &mut places, computer.clone(), inp, &mut icons);
        let gained = plus(&tree, &places);
        std::fs::remove_dir(dir.join("new")).expect("the folder out of the mount");
        fill(&mut tree, &mut places, computer.clone(), inp, &mut icons);
        [unread, opened, reread, gained, plus(&tree, &places)]
    }

    fn drive_at(mount: &Path, device: &str, fs: &str) -> Drive {
        Drive {
            mount: mount.to_path_buf(),
            device: device.into(),
            fs: fs.into(),
            label: None,
            removable: true,
            optical: false,
            total: 1,
            free: 1,
            used: 0,
            twin: false,
        }
    }

    #[test]
    fn an_opened_empty_drive_shows_a_plus_on_a_reread_only_while_it_holds_a_folder() {
        let disk = tempfile::tempdir().expect("a temp drive");
        let drive = drive_at(disk.path(), "/dev/sdb1", "ext4");
        let volumes = Snapshot::default();
        let mounts = [disk.path().to_path_buf()];
        let inp = Inputs {
            show_hidden: false,
            drives: std::slice::from_ref(&drive),
            volumes: &volumes,
            shares: &[],
            drive_mounts: &mounts,
            portable: &[],
            archives: None,
        };
        assert_eq!(
            plus_through_an_empty_open(&inp, disk.path()),
            [
                Some(true),
                Some(false),
                Some(false),
                Some(true),
                Some(false)
            ],
            "a + unread, none once opened empty or reread, a + while it holds a folder"
        );
    }

    #[test]
    fn a_second_mount_of_a_local_drive_is_local_and_a_server_backed_device_is_not() {
        let mounts = b"/dev/sda2 / btrfs rw,subvol=/@ 0 0\n\
            /dev/sda2 /home btrfs rw,subvol=/@home 0 0\n\
            /dev/rbd0 /mnt/rbd ext4 rw 0 0\n\
            /dev/nbd0 /mnt/nbd ext4 rw 0 0\n\
            nas:/export /mnt/nfs nfs4 rw 0 0\n";
        let drives = reprisefs::places::drives_from(mounts, &|_| false, &|_| None, &|_| {
            reprisefs::places::Space::default()
        });
        let table = reprisefs::places::mount_devices(mounts);
        let local = |dir: &str| local_mount(Path::new(dir), &drives, &table);
        assert!(local("/"), "the root is local");
        assert!(local("/home"), "a subvolume of the root's device is local");
        assert!(!local("/mnt/rbd"), "an rbd device waits on its cluster");
        assert!(!local("/mnt/nbd"), "an nbd device waits on its server");
        assert!(!local("/mnt/nfs"), "an NFS mount waits on its server");
        assert!(!local("/mnt/none"), "a folder with no mount is no drive");
    }

    #[test]
    fn a_server_mounted_over_a_drives_folder_is_not_local() {
        let listed = b"/dev/sdb1 /mnt/data ext4 rw 0 0\n";
        let drives = reprisefs::places::drives_from(listed, &|_| false, &|_| None, &|_| {
            reprisefs::places::Space::default()
        });
        let dir = Path::new("/mnt/data");
        let over = b"/dev/sdb1 /mnt/data ext4 rw 0 0\nnas:/export /mnt/data nfs4 rw 0 0\n";
        let table = reprisefs::places::mount_devices(over);
        assert!(
            !local_mount(dir, &drives, &table),
            "the NFS mount on top decides"
        );
        let table = reprisefs::places::mount_devices(listed);
        assert!(
            local_mount(dir, &drives, &table),
            "the drive alone is local"
        );
        assert!(
            local_mount(dir, &drives, &[]),
            "with no table the drive's own folder is local"
        );
    }

    #[test]
    fn an_opened_empty_network_mount_is_not_read_on_a_reread() {
        let (share_dir, root_dir) = (
            tempfile::tempdir().expect("a share"),
            tempfile::tempdir().expect("a root"),
        );
        let share = reprisefs::netshare::Share {
            name: "public on nas".into(),
            icon: "folder-remote".into(),
            path: share_dir.path().to_path_buf(),
            backend: "smb-share".into(),
            host: "nas".into(),
        };
        let nfs_root = drive_at(root_dir.path(), "nas:/export", "nfs4");
        let volumes = Snapshot::default();
        for (dir, drives, shares) in [
            (share_dir.path(), &[][..], std::slice::from_ref(&share)),
            (root_dir.path(), std::slice::from_ref(&nfs_root), &[][..]),
        ] {
            let mounts = [dir.to_path_buf()];
            let inp = Inputs {
                show_hidden: false,
                drives,
                volumes: &volumes,
                shares,
                drive_mounts: &mounts,
                portable: &[],
                archives: None,
            };
            assert_eq!(
                plus_through_an_empty_open(&inp, dir),
                [
                    Some(true),
                    Some(false),
                    Some(false),
                    Some(false),
                    Some(false)
                ],
                "{}: a + unread, none once opened empty, and no read for one on a reread",
                dir.display()
            );
        }
    }

    /// Re-reading an open folder keeps what was open below it and the selection on its node, when a
    /// new sibling sorts ahead of both.
    #[test]
    fn a_refill_keeps_open_subfolders_and_the_selection() {
        let home = tempfile::tempdir().expect("a temp home");
        std::fs::create_dir_all(home.path().join("b/c")).expect("mkdir b/c");
        let root_drive = Drive {
            mount: PathBuf::from("/"),
            device: "/dev/sda1".into(),
            fs: "ext4".into(),
            label: None,
            removable: false,
            optical: false,
            total: 1,
            free: 1,
            used: 0,
            twin: false,
        };
        let volumes = Snapshot::default();
        let mounts = [PathBuf::from("/")];
        let inp = Inputs {
            show_hidden: true,
            drives: std::slice::from_ref(&root_drive),
            volumes: &volumes,
            shares: &[],
            drive_mounts: &mounts,
            portable: &[],
            archives: None,
        };
        let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
        let mut tree = TreeView::default();
        let mut places = Places::default();
        build(&mut tree, &mut places, &mut icons);
        let c = Place::Folder(home.path().join("b/c"));
        follow_with(&mut tree, &mut places, &c, &inp, &mut icons, Vec::new());

        std::fs::create_dir(home.path().join("a")).expect("mkdir a");
        let here = Place::Folder(home.path().to_path_buf());
        let [(path, _)] = &refill_paths(&tree, &places, &here)[..] else {
            panic!("one opened node");
        };
        let path = path.clone();
        fill(&mut tree, &mut places, path, &inp, &mut icons);

        let b = Place::Folder(home.path().join("b"));
        let b_path = path_of(&tree, &places, &b, &mounts).expect("b's node");
        assert!(
            tree.node(&b_path)
                .is_some_and(|n| n.expanded && n.children.len() == 1),
            "b stays open over c"
        );
        assert_eq!(
            tree.selected
                .as_deref()
                .and_then(|p| place_of(&tree, &places, p)),
            Some(c),
            "the selection follows c to its new row"
        );
        assert!(
            path_of(
                &tree,
                &places,
                &Place::Folder(home.path().join("a")),
                &mounts
            )
            .is_some()
        );
    }

    #[test]
    fn a_folder_wears_its_own_icon_and_a_refill_swaps_it() {
        let home = tempfile::tempdir().expect("a temp home");
        let art = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir(home.path().join("own")).expect("mkdir own");
        let wear = |argb: u32| {
            let file = art.path().join(format!("{argb:x}.png"));
            let mut c = Canvas::new(16, 16);
            c.pixels.fill(argb);
            std::fs::write(&file, reprisekit::raster::to_png(&c)).expect("write png");
            let entry = format!("[Desktop Entry]\nIcon={}\n", file.display());
            std::fs::write(home.path().join("own/.directory"), entry).expect("write");
        };
        let volumes = Snapshot::default();
        let inp = Inputs {
            show_hidden: true,
            drives: &[],
            volumes: &volumes,
            shares: &[],
            drive_mounts: &[],
            portable: &[],
            archives: None,
        };
        let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
        let mut places: Places = vec![Place::Folder(home.path().to_path_buf())].into();
        let mut tree = TreeView::new(vec![Node::new("home", true)], Default::default());
        let worn = |tree: &TreeView| {
            let n = &tree.roots[0].children[0];
            [&n.icon, &n.open_icon].map(|c| c.as_ref().map(|c| c.get(8, 8)))
        };
        wear(0xff10_2030);
        fill(&mut tree, &mut places, vec![0], &inp, &mut icons);
        assert_eq!(worn(&tree), [Some(0xff10_2030); 2], "closed and open");
        wear(0xff40_5060);
        fill(&mut tree, &mut places, vec![0], &inp, &mut icons);
        assert_eq!(
            worn(&tree),
            [Some(0xff40_5060); 2],
            "the kept node wears the new icon"
        );
        std::fs::remove_file(home.path().join("own/.directory")).expect("rm");
        fill(&mut tree, &mut places, vec![0], &inp, &mut icons);
        assert_eq!(
            worn(&tree)[0],
            Some(reprisekit::art::standin::draw(&["folder"], 16, 1).get(8, 8)),
            "and the plain folder once it has none, Reprise's own with no theme"
        );
    }

    /// A folder shows a + box only when it holds a subfolder the tree would list: not an empty one,
    /// one holding only files, or (while hidden files are hidden) one whose only subfolder is
    /// hidden.
    #[test]
    fn only_a_folder_with_a_subfolder_has_a_plus_box() {
        let home = tempfile::tempdir().expect("a temp home");
        for d in [
            "empty",
            "files",
            "full/inner",
            "dotted/.inner",
            "listed/inner",
        ] {
            std::fs::create_dir_all(home.path().join(d)).expect("mkdir");
        }
        std::fs::write(home.path().join("files/a.txt"), "").expect("a file");
        std::fs::write(home.path().join("listed/.hidden"), "inner\n").expect("a .hidden");
        let volumes = Snapshot::default();
        let boxes = |show_hidden: bool| {
            let inp = Inputs {
                show_hidden,
                drives: &[],
                volumes: &volumes,
                shares: &[],
                drive_mounts: &[],
                portable: &[],
                archives: None,
            };
            let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
            let mut places: Places = vec![Place::Folder(home.path().to_path_buf())].into();
            let mut tree = TreeView::new(vec![Node::new("home", true)], Default::default());
            fill(&mut tree, &mut places, vec![0], &inp, &mut icons);
            tree.roots[0]
                .children
                .iter()
                .map(|n| (n.label.clone(), n.has_children))
                .collect::<Vec<_>>()
        };
        let want = |dotted| {
            [
                ("dotted", dotted),
                ("empty", false),
                ("files", false),
                ("full", true),
                ("listed", dotted),
            ]
            .map(|(l, b)| (l.to_string(), b))
            .to_vec()
        };
        assert_eq!(boxes(false), want(false), "hidden files hidden");
        assert_eq!(boxes(true), want(true), "hidden files shown");
    }

    /// The walk fills its nodes from children read beforehand (on a listing's thread) without
    /// reading the folders again: it reaches the folder though the folders are gone by then.
    #[test]
    fn follow_with_fills_from_children_read_beforehand() {
        let home = tempfile::tempdir().expect("a temp home");
        std::fs::create_dir_all(home.path().join("a/b/c")).expect("mkdir a/b/c");
        let root_drive = Drive {
            mount: PathBuf::from("/"),
            device: "/dev/sda1".into(),
            fs: "ext4".into(),
            label: None,
            removable: false,
            optical: false,
            total: 1,
            free: 1,
            used: 0,
            twin: false,
        };
        let volumes = Snapshot::default();
        let mounts = [PathBuf::from("/")];
        let inp = Inputs {
            show_hidden: true,
            drives: std::slice::from_ref(&root_drive),
            volumes: &volumes,
            shares: &[],
            drive_mounts: &mounts,
            portable: &[],
            archives: None,
        };
        let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
        let mut tree = TreeView::default();
        let mut places = Places::default();
        build(&mut tree, &mut places, &mut icons);
        let target = Place::Folder(home.path().join("a/b"));
        let read: Vec<(Place, Kids)> = to_fill(&tree, &places, &target, &mounts)
            .into_iter()
            .map(|p| {
                let kids = read_kids(&p, &inp, &[], (16, 1), &[]);
                (p, kids)
            })
            .collect();
        assert!(read.iter().any(|(p, _)| *p == target), "the target is read");
        std::fs::remove_dir_all(home.path().join("a")).expect("rm a");

        follow_with(&mut tree, &mut places, &target, &inp, &mut icons, read);
        let selected = tree.selected.as_deref().expect("a selection");
        assert_eq!(place_of(&tree, &places, selected), Some(target));
        assert!(
            tree.node(selected).is_some_and(|n| n.children.len() == 1),
            "b holds c as read"
        );
    }

    /// `follow_with` walks Desktop, Computer and the "/" drive down to a deep folder, expanding and
    /// selecting it, so the same walk works for the Move/Copy picker's tree.
    #[test]
    fn follow_opens_and_picks_a_nested_folder() {
        let home = tempfile::tempdir().expect("a temp home");
        std::fs::create_dir_all(home.path().join("a/b")).expect("mkdir a/b");
        let root_drive = Drive {
            mount: PathBuf::from("/"),
            device: "/dev/sda1".into(),
            fs: "ext4".into(),
            label: None,
            removable: false,
            optical: false,
            total: 1,
            free: 1,
            used: 0,
            twin: false,
        };
        let volumes = Snapshot::default();
        let mounts = [PathBuf::from("/")];
        let inp = Inputs {
            // A temp dir's own name starts with a dot, so every ancestor down to it must show
            // hidden entries.
            show_hidden: true,
            drives: std::slice::from_ref(&root_drive),
            volumes: &volumes,
            shares: &[],
            drive_mounts: &mounts,
            portable: &[],
            archives: None,
        };
        let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
        let mut tree = TreeView::default();
        let mut places = Places::default();
        build(&mut tree, &mut places, &mut icons);

        let target = Place::Folder(home.path().join("a/b"));
        follow_with(
            &mut tree,
            &mut places,
            &target,
            &inp,
            &mut icons,
            Vec::new(),
        );

        assert_eq!(
            tree.selected
                .as_deref()
                .and_then(|p| place_of(&tree, &places, p)),
            Some(target)
        );
        let a_path = path_of(
            &tree,
            &places,
            &Place::Folder(home.path().join("a")),
            &mounts,
        )
        .expect("a's own node");
        assert!(
            tree.node(&a_path).is_some_and(|n| n.expanded),
            "the folder's ancestor is expanded"
        );
    }

    /// A place the tree lists twice (Documents under the Desktop and under Home) wears its icon
    /// in both nodes once the icon lands.
    #[test]
    fn a_place_listed_twice_wears_its_landed_icon_in_both_nodes() {
        let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
        let mut places = Places::default();
        let art = "/nowhere/documents.png";
        let own = Own::Named(vec![art.into()]);
        let roots = ["Documents", "Documents"]
            .map(|l| tree_node(&mut places, l, Place::Documents, false, &own, &mut icons));
        let mut tree = TreeView::new(roots.into(), Default::default());
        let mut c = Canvas::new(16, 16);
        c.pixels.fill(0xff10_2030);
        icons.put_file(art, places.px, Some(c));
        assert!(land_icons(&mut tree, &mut places, &mut icons));
        let worn: Vec<_> = (tree.roots.iter())
            .map(|n| n.icon.as_ref().map(|c| c.get(8, 8)))
            .collect();
        assert_eq!(worn, [Some(0xff10_2030); 2]);
    }

    #[test]
    fn a_read_marks_a_mount_point_and_leaves_a_plain_folder_unmarked() {
        let plain = tempfile::tempdir().expect("a temp dir");
        let volumes = Snapshot::default();
        let inp = Inputs {
            show_hidden: true,
            drives: &[],
            volumes: &volumes,
            shares: &[],
            drive_mounts: &[],
            portable: &[],
            archives: None,
        };
        let own = |dir: &Path| Own::read(&Place::Folder(dir.into()), &inp, (16, 1), &[]);
        // procfs is mounted on /proc on every Linux system.
        assert_eq!(own(Path::new("/proc")), Own::Mount);
        assert_eq!(own(plain.path()), Own::None);
    }

    #[test]
    fn a_favorites_refill_keeps_the_mount_mark_a_read_set_on_a_pinned_folder() {
        let volumes = Snapshot::default();
        let inp = Inputs {
            show_hidden: true,
            drives: &[],
            volumes: &volumes,
            shares: &[],
            drive_mounts: &[],
            portable: &[],
            archives: None,
        };
        let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
        let mut places = Places::default();
        let mut tree = TreeView::new(Vec::new(), treeview::Style::Nav);
        let share = Place::Folder("/srv/share".into());
        let pinned = || vec![(String::new(), share.clone())];
        let srv = vec![(String::new(), Place::Folder("/srv".into()))];
        build_nav(
            &mut tree,
            &mut places,
            &mut icons,
            pinned(),
            srv,
            &inp,
            (16, 1),
            &[],
        );
        let kids = vec![(String::new(), share.clone(), Some(false), Own::Mount)];
        fill_with(&mut tree, &mut places, vec![1], kids, &inp, &mut icons);
        assert!(places.is_mount(&share), "the read marks the mount point");

        refill_favorites(
            &mut tree,
            &mut places,
            &mut icons,
            pinned(),
            &inp,
            (16, 1),
            &[],
        );
        assert!(places.is_mount(&share));
    }

    #[test]
    fn renaming_the_documents_folder_keeps_the_desktops_documents_node() {
        let docs = Place::Documents.path().expect("a Documents folder");
        let papers = docs.with_file_name("Papers");
        let mut places = Places::from(vec![Place::Documents, Place::Folder(docs.join("Notes"))]);

        assert!(follow_rename(&mut places, &docs, &papers));
        assert_eq!(
            *places,
            [Place::Documents, Place::Folder(papers.join("Notes"))]
        );
    }
}
