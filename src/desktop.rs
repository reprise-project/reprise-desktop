//! Desktop icons: entries from the desktop directory, the system icons,
//! names and clipboard rules. The grid, the cell drawing and the rename box
//! live in `reprisekit::controls::iconview`.

use reprisefs::apps::{self, AppEntry};
use reprisefs::program::Program;
use reprisefs::{icons, names, places};
pub use reprisekit::controls::iconview::*;
use reprisekit::controls::shellview;
use reprisekit::tr;
use std::path::{Path, PathBuf};

pub const DRAG_PX: i32 = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Launch(Box<AppEntry>),
    Open(PathBuf),
    /// A program file ([`reprisefs::program::program`]): opening runs it in its own folder.
    Run(PathBuf, Program),
    Uri(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    File,
    /// The Recycle Bin: opens the trash, takes drops, cannot be renamed,
    /// cut or deleted.
    RecycleBin,
    /// Documents, Computer, Home: open a place, cannot be cut; Delete only
    /// hides the icon and Rename changes its label.
    Place(Place),
}

impl Kind {
    /// A system icon's saved-cell key, `/`-led so no file name can take it; None for a file.
    pub fn system_key(self) -> Option<String> {
        match self {
            Kind::File => None,
            Kind::RecycleBin => Some("/recycle-bin".into()),
            Kind::Place(p) => Some(format!("/{}", p.config_name())),
        }
    }
}

/// Every system icon's name, which keyed its saved cell before [`Kind::system_key`], with that
/// key: listed in `system_icons` or not.
pub fn old_system_keys() -> [(String, String); 4] {
    let place = |p: Place| (p.key(), Kind::Place(p).system_key().unwrap_or_default());
    [
        place(Place::Documents),
        place(Place::Computer),
        place(Place::Home),
        (
            "Recycle Bin".into(),
            Kind::RecycleBin.system_key().unwrap_or_default(),
        ),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Documents,
    Computer,
    Home,
}

impl Place {
    pub fn from_config(name: &str) -> Option<Place> {
        Some(match name {
            "documents" => Place::Documents,
            "computer" => Place::Computer,
            "home" => Place::Home,
            _ => return None,
        })
    }

    pub fn config_name(self) -> &'static str {
        match self {
            Place::Documents => "documents",
            Place::Computer => "computer",
            Place::Home => "home",
        }
    }

    pub fn label(self) -> String {
        match self {
            Place::Documents => tr!("desk-place-documents"),
            Place::Computer => tr!("desk-place-computer"),
            Place::Home => places::home_label(),
        }
    }

    /// The icon's grid-position key: its English label, whatever the language.
    fn key(self) -> String {
        match self {
            Place::Documents => "Documents".into(),
            Place::Computer => "Computer".into(),
            Place::Home => places::home_label(),
        }
    }
}

pub fn place_shown(
    name: &str,
    names: &std::collections::BTreeMap<String, String>,
) -> Option<DesktopEntry> {
    let mut entry = place(name)?;
    if let Some(label) = names.get(name) {
        entry.label = label.clone();
    }
    Some(entry)
}

pub fn rename_place(
    names: &mut std::collections::BTreeMap<String, String>,
    place: Place,
    typed: &str,
) -> bool {
    let typed = typed.trim();
    if typed.is_empty() {
        return false;
    }
    let key = place.config_name();
    let default = place.label();
    let current = names.get(key).unwrap_or(&default);
    if typed == current {
        return false;
    }
    if typed == default {
        names.remove(key);
    } else {
        names.insert(key.to_string(), typed.to_string());
    }
    true
}

/// What the rename box's `typed` plus `hidden_ext` does to `entry`'s type; a name the rename
/// refuses, or a folder's, leaves it.
pub fn new_ending(
    entry: &DesktopEntry,
    typed: &str,
    hidden_ext: &str,
    globs: &reprisefs::apps::MimeDb,
) -> names::Ending {
    let wanted = format!("{}{hidden_ext}", typed.trim());
    match names::verdict(&entry.name, &wanted, &[]) {
        names::Verdict::Rename(name) if !entry.is_dir => names::ending(&entry.name, &name, globs),
        _ => names::Ending::Stays,
    }
}

/// Renames `entry` to `typed` plus `hidden_ext`, the extension its rename box left off.
pub fn rename_file(
    entry: &DesktopEntry,
    typed: &str,
    hidden_ext: &str,
) -> Result<Option<PathBuf>, String> {
    let typed = typed.trim();
    let (Some(dir), Some(old)) = (entry.path.parent(), entry.path.file_name()) else {
        return Ok(None);
    };
    if typed.is_empty() {
        return Ok(None);
    }
    let old = old.to_string_lossy();
    let wanted = format!("{typed}{hidden_ext}");
    match names::verdict(&old, &wanted, &[]) {
        names::Verdict::Cancel => Ok(None),
        names::Verdict::Refuse(text) => Err(text),
        names::Verdict::Rename(name) => {
            let to = dir.join(name);
            reprisefs::hidden::rename(&entry.path, &to)
                .map_err(|e| names::failed_text(&old, &e))?;
            Ok(Some(to))
        }
    }
}

/// The rename box for `entry`, holding its label. Under [`names::Extensions::Hide`] all of it is
/// selected; otherwise a file whose label shows its extension has the stem selected.
pub fn rename_edit(
    entry: &DesktopEntry,
    shown: names::Extensions,
) -> reprisekit::textedit::TextEdit {
    let whole = shown == names::Extensions::Hide
        || entry.kind != Kind::File
        || entry.is_dir
        || entry.label_is_name_key()
        || !entry.hidden_ext().is_empty();
    reprisekit::textedit::TextEdit::rename(&entry.label, whole)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopEntry {
    /// The file name on disk, lossy when it is not UTF-8 (a system icon's
    /// default label). Never `Name=`.
    pub name: String,
    pub label: String,
    pub icon: String,
    pub target: Target,
    pub path: PathBuf,
    pub shortcut: bool,
    /// A symlink to nothing, as the scan followed it: its icon wears the mark of a broken link.
    pub broken: bool,
    pub kind: Kind,
    /// Opens as a folder, a symlink to one included, as the scan found it: menus and drops ask
    /// this instead of the file system.
    pub is_dir: bool,
    /// An untrusted application `.desktop` file, as the scan read it: the menu's Allow Launching.
    pub allow_launching: bool,
    /// A folder's picture as the scan read it, which the icon wears once the thumbnail helper has
    /// made it.
    pub picture: Option<FolderPicture>,
    /// A zip that opens as a compressed folder, as the scan found it.
    pub zip: Option<Zip>,
    pub facts: Facts,
}

/// What Arrange Icons By sorts a file's icon by, as the scan read it: the size, Type text and
/// modification time Explorer's Details columns show for it. A place's is empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub size: u64,
    pub type_text: String,
    pub mtime: Option<i64>,
}

/// What Arrange Icons By lays the icons out by, saved as the state file's `desktop_sort`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ArrangeBy {
    #[default]
    Name,
    Size,
    Type,
    Modified,
}

impl ArrangeBy {
    pub const ALL: [ArrangeBy; 4] = [
        ArrangeBy::Name,
        ArrangeBy::Size,
        ArrangeBy::Type,
        ArrangeBy::Modified,
    ];

    fn field(self) -> shellview::Field {
        match self {
            ArrangeBy::Name => shellview::Field::Name,
            ArrangeBy::Size => shellview::Field::Size,
            ArrangeBy::Type => shellview::Field::Kind,
            ArrangeBy::Modified => shellview::Field::Modified,
        }
    }
}

/// The indices of `entries` in the order the icons flow down the columns under `by`: the places
/// first as listed, then the files by Explorer's key for the column ([`shellview::SortBy`]),
/// folders first. Ties keep the listing's order, which is by name.
pub fn arrange_order(entries: &[DesktopEntry], by: ArrangeBy) -> Vec<usize> {
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by_cached_key(|&i| {
        let e = &entries[i];
        if e.kind != Kind::File {
            return (false, false, shellview::SortBy::Name);
        }
        let folder = e.is_dir && !e.shortcut;
        let f = &e.facts;
        let key = shellview::SortBy::file(by.field(), folder, f.size, &f.type_text, f.mtime);
        (true, !folder, key)
    });
    order
}

/// A zip on the desktop, as the scan found it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Zip {
    /// Files dropped onto it go in ([`reprisefs::zipwrite::takes_writes`]).
    pub writes: bool,
    /// It takes writes and flags an encrypted entry ([`reprisefs::archive::zip_flags_encryption`]):
    /// its menu offers Remove Password... and Change Password... in place of Add a Password....
    pub locked: bool,
}

/// A folder's picture ([`reprisefs::meta::folder_picture`]) and, for one inside the folder, its
/// modification and change times and size. One elsewhere may sit on a mount that never answers: no stamp.
/// Or an AppImage, whose thumbnail is its icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderPicture {
    pub path: PathBuf,
    pub stamp: Option<PictureStamp>,
    /// The icon itself, not a picture standing in a drawn folder.
    pub whole: bool,
}

/// A picture file's modification time, change time and size.
pub type PictureStamp = (std::time::SystemTime, (i64, i64), u64);

fn picture_stamp(m: impl std::borrow::Borrow<std::fs::Metadata>) -> Option<PictureStamp> {
    use std::os::unix::fs::MetadataExt;
    let m = m.borrow();
    Some((m.modified().ok()?, (m.ctime(), m.ctime_nsec()), m.len()))
}

impl FolderPicture {
    /// `path`, the picture of `folder`, stamped by lstat when it is inside `folder`.
    fn read(folder: &Path, path: PathBuf) -> FolderPicture {
        let stamp = (path.starts_with(folder))
            .then(|| std::fs::symlink_metadata(&path).ok())
            .flatten()
            .and_then(picture_stamp);
        FolderPicture {
            path,
            stamp,
            whole: false,
        }
    }
}

impl DesktopEntry {
    /// The extension `label` hides (".txt"), or "" when nothing is hidden;
    /// a rename puts it back on the typed name.
    pub fn hidden_ext(&self) -> &str {
        self.name.strip_prefix(self.label.as_str()).unwrap_or("")
    }

    pub fn shortcut_base(&self) -> &str {
        if self.label_is_name_key() {
            &self.label
        } else {
            &self.name
        }
    }

    /// A launcher or a web link in the desktop folder: its label is the
    /// file's `Name=`, which a rename changes while the file keeps its name.
    pub fn label_is_name_key(&self) -> bool {
        match self.target {
            Target::Launch(_) => true,
            Target::Uri(_) => self.kind == Kind::File,
            Target::Open(_) | Target::Run(..) => false,
        }
    }

    /// The key of its saved grid cell: its file name, or a system icon's [`Kind::system_key`].
    pub fn cell_key(&self) -> std::borrow::Cow<'_, str> {
        (self.kind.system_key()).map_or(self.name.as_str().into(), Into::into)
    }

    pub fn id(&self) -> IconId {
        match self.kind {
            Kind::File => IconId::File(self.path.clone()),
            kind => IconId::System(kind),
        }
    }
}

/// Which icon a menu or drag is aimed at. A rescan reorders `entries`, so
/// this is resolved to an index (`find`) only when the command runs.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IconId {
    File(PathBuf),
    System(Kind),
}

impl DesktopEntry {
    pub fn is(&self, id: &IconId) -> bool {
        match id {
            IconId::File(path) => self.kind == Kind::File && self.path == *path,
            IconId::System(kind) => self.kind == *kind,
        }
    }
}

pub fn find(entries: &[DesktopEntry], id: &IconId) -> Option<usize> {
    entries.iter().position(|e| e.is(id))
}

pub fn place(name: &str) -> Option<DesktopEntry> {
    let place = Place::from_config(name)?;
    let entry = |icon: &str, target: Target, path: PathBuf| DesktopEntry {
        name: place.key(),
        label: place.label(),
        is_dir: matches!(target, Target::Open(_)),
        allow_launching: false,
        picture: None,
        icon: icon.into(),
        target,
        path,
        shortcut: false,
        broken: false,
        kind: Kind::Place(place),
        zip: None,
        facts: Default::default(),
    };
    match place {
        Place::Documents => {
            let docs = places::user_dir("DOCUMENTS", "Documents")?;
            Some(entry("folder-documents", Target::Open(docs.clone()), docs))
        }
        Place::Computer => Some(entry(
            "computer",
            Target::Uri("computer:///".into()),
            PathBuf::from("/"),
        )),
        Place::Home => {
            let home = PathBuf::from(std::env::var_os("HOME")?);
            Some(entry("user-home", Target::Open(home.clone()), home))
        }
    }
}

/// The argument vector that opens a system icon's place, run with no
/// shell. `reprise-explorer` is the file manager, and it takes either a
/// directory or one of its special names ("Computer", "Recycle Bin"),
/// which is what the GVfs URIs on these entries stand for. It ships in the same package as the compositor, so there is
/// no fallback. None for a place whose path is not UTF-8, which no
/// `Exec=` line can hold.
pub fn place_argv(entry: &DesktopEntry) -> Option<Vec<String>> {
    let explorer = |place: &str| vec!["reprise-explorer".to_string(), place.to_string()];
    Some(match (&entry.target, entry.kind) {
        (Target::Launch(app), _) => reprisefs::apps::exec_argv(&app.exec_line),
        (_, Kind::RecycleBin) => explorer("Recycle Bin"),
        (_, Kind::Place(Place::Computer)) => explorer("Computer"),
        (Target::Open(path), _) => explorer(path.to_str()?),
        (Target::Run(path, _), _) => vec![path.to_str()?.to_string()],
        (Target::Uri(uri), _) => vec!["xdg-open".to_string(), uri.clone()],
    })
}

pub fn place_command(entry: &DesktopEntry) -> Option<String> {
    place_argv(entry).map(|argv| reprisefs::apps::command_line(&argv))
}

pub fn recycle_bin(files: PathBuf, empty: bool) -> DesktopEntry {
    DesktopEntry {
        name: "Recycle Bin".into(),
        label: tr!("desk-recycle-bin"),
        icon: if empty {
            "user-trash".into()
        } else {
            "user-trash-full".into()
        },
        target: Target::Uri("trash:///".into()),
        path: files,
        shortcut: false,
        broken: false,
        kind: Kind::RecycleBin,
        is_dir: false,
        allow_launching: false,
        picture: None,
        zip: None,
        facts: Default::default(),
    }
}

pub fn desktop_dir() -> Option<PathBuf> {
    places::user_dir("DESKTOP", "Desktop")
}

pub fn shell_place(kind: &Kind) -> Option<reprisefs::places::ShellPlace> {
    use reprisefs::places::ShellPlace;
    Some(match kind {
        Kind::File => return None,
        Kind::RecycleBin => ShellPlace::RecycleBin,
        Kind::Place(Place::Documents) => ShellPlace::Documents,
        Kind::Place(Place::Computer) => ShellPlace::Computer,
        Kind::Place(Place::Home) => ShellPlace::Home,
    })
}

/// What a reader hears icon `e` is, after its name: a system folder, else the Type the scan
/// read for it as Explorer's Type column gives it.
pub fn kind_text(e: &DesktopEntry) -> String {
    match e.kind {
        Kind::RecycleBin | Kind::Place(_) => tr!("desk-kind-system-folder"),
        Kind::File => e.facts.type_text.clone(),
    }
}

pub fn document_tip(icon: &str) -> Option<String> {
    Some(match icon {
        "folder-documents" => tr!("desk-tip-documents"),
        "folder-pictures" => tr!("desk-tip-pictures"),
        "folder-music" => tr!("desk-tip-music"),
        "folder-videos" => tr!("desk-tip-videos"),
        "folder-download" => tr!("desk-tip-downloads"),
        _ => return None,
    })
}

/// Whether Allow Launching applies to a file at `path` opening `target`: shown as a plain file,
/// it holds a displayable application ([`apps::Launchable::Asks`]). Reads the file, so a host
/// asks it off its event loop.
pub fn can_allow_launching_at(path: &Path, target: &Target) -> bool {
    matches!(target, Target::Open(_)) && matches!(apps::launchable(path), apps::Launchable::Asks(_))
}

/// What a file or folder found outside the desktop is, for its menu and for opening it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFacts {
    pub is_dir: bool,
    /// What opening it does ([`file_target`]).
    pub target: Target,
    /// [`can_allow_launching_at`].
    pub allow_launching: bool,
    /// The zip Compress to makes of it, named past its folder's names, which naming it lists.
    pub compress: Option<String>,
}

impl FileFacts {
    /// A plain file at `path`, for a path whose facts were never read.
    pub fn plain(path: &Path) -> FileFacts {
        FileFacts {
            is_dir: false,
            target: Target::Open(path.to_path_buf()),
            allow_launching: false,
            compress: None,
        }
    }
}

/// The [`FileFacts`] of `path`. Stats it and reads a `.desktop` file, so a host asks it off its
/// event loop.
pub fn file_facts(path: &Path) -> FileFacts {
    let is_dir = path.is_dir();
    let target = file_target(path);
    let allow_launching = !is_dir && can_allow_launching_at(path, &target);
    let paths = [path.to_path_buf()];
    let taken = |name: &std::ffi::OsStr| path.with_file_name(name).symlink_metadata().is_ok();
    // A share's root would zip the whole share.
    let share = || {
        let mounts = std::fs::read("/proc/self/mounts").unwrap_or_default();
        let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        places::is_share_root(mounts, &real)
    };
    let compress = (!(is_dir && share()))
        .then(|| {
            reprisefs::compress::target(&paths, reprisefs::compress::one_folder(&paths), taken)
        })
        .flatten()
        .and_then(|c| Some(c.zip.file_name()?.to_string_lossy().into_owned()));
    FileFacts {
        is_dir,
        target,
        allow_launching,
        compress,
    }
}

/// What opening the file or folder at `path` does, as its icon would in the
/// desktop folder: a trusted launcher runs, a link opens its URL, a program runs.
pub fn file_target(path: &Path) -> Target {
    let Ok(meta) = std::fs::metadata(path) else {
        return Target::Open(path.to_path_buf());
    };
    match apps::shortcut_at(path, &meta) {
        Some(sc) => shortcut_target(sc),
        None => plain_target(path, &meta),
    }
}

/// What opening a file that is no shortcut does: runs a program, opens anything else.
fn plain_target(path: &Path, meta: &std::fs::Metadata) -> Target {
    match reprisefs::program::program(path, meta) {
        Some(program) => Target::Run(path.to_path_buf(), program),
        None => Target::Open(path.to_path_buf()),
    }
}

fn shortcut_target(sc: apps::Shortcut) -> Target {
    match sc {
        apps::Shortcut::App(app) => Target::Launch(Box::new(app)),
        apps::Shortcut::Link(link) => Target::Uri(link.url),
    }
}

/// What opening a file's `target` runs, with no shell: a launcher's plan ([`apps::LaunchPlan`])
/// in its app scope and folder, which stats its program's path. A program's is its bare path:
/// hosts start a [`Target::Run`] through `run_program`, which may put a script in a terminal.
pub fn opening(
    target: &Target,
    mime: &apps::MimeDb,
    programs: &[AppEntry],
    terminal: &str,
) -> Result<reprisefs::props::Opening, apps::ExecRefused> {
    let bare = |argv| reprisefs::props::Opening {
        argv,
        app: None,
        dir: None,
    };
    Ok(match target {
        Target::Launch(app) => apps::launch_plan(app, terminal)?.opening(),
        Target::Open(path) => bare(
            match reprisefs::props::open_in(path, mime, programs, terminal)? {
                Some(open) => open.argv,
                None => apps::open_argv_for(path),
            },
        ),
        Target::Run(path, _) => bare(vec![path.into()]),
        Target::Uri(uri) => bare(vec!["xdg-open".into(), uri.into()]),
    })
}

/// `dir`'s files as desktop icons, hidden ones only with `show_hidden`. It reads the files, so a
/// host runs it off its event loop; a plain file wears its type's generic icon until
/// [`wear_file_icons`] picks the theme's best.
pub fn scan(
    dir: &Path,
    globs: &reprisefs::apps::MimeDb,
    shown: names::Extensions,
    show_hidden: bool,
) -> Vec<DesktopEntry> {
    scan_with(
        dir,
        globs,
        (shown, show_hidden),
        Followed::of,
        reprisefs::listing::LINK_WAIT,
    )
}

/// [`scan`] with `follow` reading the symlinks' targets as [`reprisefs::listing::follow_links`] does.
fn scan_with(
    dir: &Path,
    globs: &reprisefs::apps::MimeDb,
    (shown, show_hidden): (names::Extensions, bool),
    follow: fn(&Path) -> Followed,
    wait: std::time::Duration,
) -> Vec<DesktopEntry> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            log::debug!("{}: {e}", dir.display());
            return Vec::new();
        }
        Err(e) => {
            log::warn!("{}: {e}", dir.display());
            return Vec::new();
        }
    };
    let listed = reprisefs::hidden::Listed::read(dir);
    // The entry's own type comes from the listing (d_type).
    let (mut links, plain): (Vec<_>, Vec<_>) = rd
        .flatten()
        .filter(|e| show_hidden || !listed.hides(&e.file_name()))
        .map(|e| (e.path(), e.file_type().is_ok_and(|t| t.is_symlink())))
        .partition(|(_, symlink)| *symlink);
    let plain = plain
        .into_iter()
        .map(|(p, _)| entry_with(Followed::of(&p), p, false, globs, shown));
    links.sort();
    let links: Vec<PathBuf> = links.into_iter().map(|(p, _)| p).collect();
    let mut followed =
        reprisefs::listing::follow_links(links.clone(), follow, wait, None).into_iter();
    let links = links
        .into_iter()
        .map(|p| entry_with(followed.next().unwrap_or_default(), p, true, globs, shown));
    let mut folders = Vec::new();
    let mut files = Vec::new();
    for e in plain.chain(links) {
        if e.is_dir && !e.shortcut {
            folders.push(e);
        } else {
            files.push(e);
        }
    }
    // Ties (two launchers with one Name=, names differing only in case)
    // break on the file name: read_dir's order is the filesystem's hash
    // order and differs from one machine to the next.
    folders.sort_by_cached_key(|e| (e.name.to_lowercase(), e.name.clone()));
    files.sort_by_cached_key(|e| (e.shortcut_base().to_lowercase(), e.name.clone()));
    folders.extend(files);
    folders
}

/// Everything a desktop icon reads through a symlink, so all that may wait on another file system
/// runs where [`scan`] follows links. The default is a link that is dangling or whose target
/// never answered.
#[derive(Default)]
struct Followed {
    /// A file system is mounted here; nothing inside it is read, as it may never answer.
    mount_root: bool,
    /// Nothing is at the end of the link.
    gone: bool,
    meta: Option<std::fs::Metadata>,
    /// A folder's own icon and picture ([`reprisefs::meta::folder_look`]).
    folder_icon: Option<String>,
    picture: Option<FolderPicture>,
    shortcut: Option<apps::Shortcut>,
    target: Option<Target>,
    allow_launching: bool,
}

impl Followed {
    fn of(path: &Path) -> Followed {
        if reprisefs::listing::is_mount_root(path) {
            return Followed {
                mount_root: true,
                ..Followed::default()
            };
        }
        let meta = match std::fs::metadata(path) {
            Ok(meta) => meta,
            Err(e) => {
                return Followed {
                    gone: reprisefs::listing::is_gone(&e),
                    ..Followed::default()
                };
            }
        };
        if meta.is_dir() {
            let (folder_icon, picture) = reprisefs::meta::folder_look(path);
            return Followed {
                folder_icon,
                picture: picture.map(|p| FolderPicture::read(path, p)),
                meta: Some(meta),
                ..Followed::default()
            };
        }
        if let Some(sc) = apps::shortcut_at(path, &meta) {
            return Followed {
                shortcut: Some(sc),
                meta: Some(meta),
                ..Followed::default()
            };
        }
        let target = plain_target(path, &meta);
        Followed {
            allow_launching: can_allow_launching_at(path, &target),
            target: Some(target),
            meta: Some(meta),
            ..Followed::default()
        }
    }
}

/// The icon for `path` as `followed` describes it; a link without metadata shows as a plain file
/// and reads nothing through it. `path` keeps a name that is not UTF-8; only `name` and the label
/// show it lossily.
fn entry_with(
    followed: Followed,
    path: PathBuf,
    symlink: bool,
    globs: &reprisefs::apps::MimeDb,
    shown: names::Extensions,
) -> DesktopEntry {
    let file_name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let Followed {
        mount_root,
        gone,
        meta,
        folder_icon,
        picture,
        shortcut,
        target,
        allow_launching,
    } = followed;
    let is_dir = mount_root || meta.as_ref().is_some_and(|m| m.is_dir());
    let mime = (!is_dir).then(|| globs.mime_of_name(&file_name)).flatten();
    let broken = symlink && gone;
    let (size, mtime) =
        reprisefs::listing::own_size_modified(&path, symlink, meta.as_ref()).unwrap_or((0, None));
    let facts = Facts {
        size,
        type_text: match broken {
            true => reprisefs::listing::broken_shortcut_text(),
            false => reprisefs::listing::type_text(
                globs,
                &path,
                (is_dir, symlink),
                shortcut.as_ref(),
                mime.as_deref(),
            ),
        },
        mtime,
    };
    if is_dir {
        let icon = folder_icon.unwrap_or_else(|| "folder".into());
        return DesktopEntry {
            label: file_name.clone(),
            name: file_name,
            icon,
            target: Target::Open(path.clone()),
            path,
            shortcut: symlink,
            broken: false,
            kind: Kind::File,
            is_dir: true,
            allow_launching: false,
            picture,
            zip: None,
            facts,
        };
    }
    if let Some(sc) = shortcut {
        let (label, icon) = (sc.name().to_string(), sc.icon().to_string());
        return DesktopEntry {
            name: file_name,
            label,
            icon,
            target: shortcut_target(sc),
            path,
            shortcut: true,
            broken: false,
            kind: Kind::File,
            is_dir: false,
            allow_launching: false,
            picture: None,
            zip: None,
            facts,
        };
    }
    let zip = (mime.as_deref() == Some("application/zip") && !symlink).then(|| {
        let writes = meta.as_ref().is_some_and(reprisefs::zipwrite::takes_writes);
        Zip {
            writes,
            locked: writes && reprisefs::archive::zip_flags_encryption(&path),
        }
    });
    let picture = (mime.as_deref() == Some(reprisefs::appimage::MIME)).then(|| FolderPicture {
        path: path.clone(),
        stamp: meta.as_ref().and_then(picture_stamp),
        whole: true,
    });
    let target = target.unwrap_or_else(|| Target::Open(path.clone()));
    let icon = file_icon(
        mime.as_deref(),
        &path,
        runs(&target, allow_launching),
        &|_| false,
    );
    DesktopEntry {
        label: names::label_for(&file_name, globs, shown),
        allow_launching,
        picture,
        name: file_name,
        icon,
        target,
        path,
        shortcut: symlink,
        broken,
        kind: Kind::File,
        is_dir: false,
        zip,
        facts,
    }
}

/// Gives each plain file in `entries` the first icon of its type the theme carries (`has`).
pub fn wear_file_icons(
    entries: &mut [DesktopEntry],
    globs: &reprisefs::apps::MimeDb,
    has: &dyn Fn(&str) -> bool,
) {
    for e in entries {
        if e.kind == Kind::File
            && !e.is_dir
            && matches!(e.target, Target::Open(_) | Target::Run(..))
        {
            e.icon = file_icon(
                globs.mime_of_name(&e.name).as_deref(),
                &e.path,
                runs(&e.target, e.allow_launching),
                has,
            );
        }
    }
}

/// Whether a plain file wears a program's icon: opening runs it, or it is a launcher not allowed
/// to launch yet.
fn runs(target: &Target, allow_launching: bool) -> bool {
    allow_launching || matches!(target, Target::Run(..))
}

fn file_icon(mime: Option<&str>, path: &Path, program: bool, has: &dyn Fn(&str) -> bool) -> String {
    match program {
        true => icons::pick_program_icon(mime, path, has),
        false => icons::pick_icon(mime, path, has),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_places_have_a_tip_and_a_file_none() {
        use reprisefs::places::ShellPlace;
        assert_eq!(shell_place(&Kind::File), None);
        assert_eq!(shell_place(&Kind::RecycleBin), Some(ShellPlace::RecycleBin));
        for (p, want) in [
            (Place::Documents, ShellPlace::Documents),
            (Place::Computer, ShellPlace::Computer),
            (Place::Home, ShellPlace::Home),
        ] {
            assert_eq!(shell_place(&Kind::Place(p)), Some(want));
        }
        reprisekit::pins::fonts();
        let theme = reprisekit::theme::Theme::default();
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        for p in [
            ShellPlace::Documents,
            ShellPlace::Computer,
            ShellPlace::Home,
            ShellPlace::RecycleBin,
        ] {
            let lines = [p.tip().to_string()];
            let (w, h) = reprisekit::controls::infotip::size(&text, &theme, &lines);
            assert_eq!(h, 25, "{p:?}: one 13 px line in 5 px of padding");
            assert!(w <= 330, "{p:?}: {w} px wide");
        }
    }

    fn fixture(name: &str) -> PathBuf {
        let base =
            std::env::temp_dir().join(format!("reprise-desktop-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Holds a test's follow of a dead link, as a lookup on a stopped mount does, until its
    /// [`Opens`] drops or a minute passes, so no follow thread outlives its test for long.
    struct Gate {
        open: std::sync::Mutex<bool>,
        opened: std::sync::Condvar,
    }

    impl Gate {
        const fn new() -> Gate {
            Gate {
                open: std::sync::Mutex::new(false),
                opened: std::sync::Condvar::new(),
            }
        }

        fn hold(&self) {
            let open = self.open.lock().unwrap_or_else(|e| e.into_inner());
            drop(
                self.opened
                    .wait_timeout_while(open, std::time::Duration::from_secs(60), |o| !*o),
            );
        }
    }

    struct Opens(&'static Gate);
    impl Drop for Opens {
        fn drop(&mut self) {
            *self.0.open.lock().unwrap_or_else(|e| e.into_inner()) = true;
            self.0.opened.notify_all();
        }
    }

    #[test]
    fn place_command_for_a_folder_that_is_not_utf8_is_none() {
        use std::os::unix::ffi::OsStrExt;
        let docs = |path: PathBuf| DesktopEntry {
            name: "Documents".into(),
            label: "Documents".into(),
            icon: "folder-documents".into(),
            target: Target::Open(path.clone()),
            path,
            shortcut: false,
            broken: false,
            kind: Kind::Place(Place::Documents),
            is_dir: false,
            allow_launching: false,
            picture: None,
            zip: None,
            facts: Default::default(),
        };
        assert_eq!(
            place_command(&docs(PathBuf::from("/home/u/Docs"))).as_deref(),
            Some("reprise-explorer /home/u/Docs")
        );
        let odd = PathBuf::from(std::ffi::OsStr::from_bytes(b"/home/u/Docs\xff"));
        assert_eq!(place_command(&docs(odd)), None);
    }

    #[test]
    fn a_shortcut_to_a_place_opens_that_place() {
        use reprisefs::apps;
        let argv = |e: &DesktopEntry| {
            let exec = place_command(e).unwrap();
            let text = apps::launcher_text("s", None, apps::Launch::Exec(&exec)).unwrap();
            let app = apps::parse_desktop(&text, &"s.desktop".parse().unwrap()).unwrap();
            apps::launch_argv(&app, "foot").unwrap()
        };
        let bin = recycle_bin(PathBuf::from("/t/files"), false);
        assert_eq!(argv(&bin), ["reprise-explorer", "Recycle Bin"]);
        let pc = place("computer").unwrap();
        assert_eq!(argv(&pc), ["reprise-explorer", "Computer"]);
        let docs = DesktopEntry {
            target: Target::Open(PathBuf::from("/home/u/it's mine")),
            kind: Kind::Place(Place::Documents),
            ..pc
        };
        assert_eq!(argv(&docs), ["reprise-explorer", "/home/u/it's mine"]);
    }

    fn file_entry(path: PathBuf, label: &str) -> DesktopEntry {
        DesktopEntry {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            label: label.into(),
            icon: "text-x-generic".into(),
            target: Target::Open(path.clone()),
            path,
            shortcut: false,
            broken: false,
            kind: Kind::File,
            is_dir: false,
            allow_launching: false,
            picture: None,
            zip: None,
            facts: Default::default(),
        }
    }

    #[test]
    fn rename_file_keeps_the_hidden_extension_and_stays_in_the_folder() {
        let dir = fixture("rename-ok");
        let _c = Cleanup(dir.clone());
        std::fs::write(dir.join("notes.txt"), "a").unwrap();
        let entry = file_entry(dir.join("notes.txt"), "notes");
        assert_eq!(
            rename_file(&entry, "  notes ", entry.hidden_ext()),
            Ok(None)
        );
        assert_eq!(rename_file(&entry, "", entry.hidden_ext()), Ok(None));
        assert_eq!(
            rename_file(&entry, "report", entry.hidden_ext()),
            Ok(Some(dir.join("report.txt")))
        );
        assert_eq!(std::fs::read(dir.join("report.txt")).unwrap(), b"a");
    }

    #[test]
    fn a_new_name_reads_its_ending_with_the_hidden_one_put_back() {
        use names::Ending;
        let dir = fixture("rename-ending");
        let _c = Cleanup(dir.clone());
        std::fs::write(dir.join("a.txt"), "").expect("write");
        std::fs::create_dir(dir.join("b.txt")).expect("mkdir");
        let globs = reprisefs::apps::MimeDb::parse(["50:text/plain:*.txt\n50:image/png:*.png\n"]);
        let list = scan(&dir, &globs, names::Extensions::Hide, false);
        let entry = |name: &str| list.iter().find(|e| e.name == name).expect("listed");
        let file = entry("a.txt");
        let ends = |typed: &str, ext: &str| new_ending(file, typed, ext, &globs);
        assert_eq!(ends("a.png", file.hidden_ext()), Ending::Stays);
        assert_eq!(ends("a.png", ""), Ending::Changes(".txt".into()));
        assert_eq!(ends("no. 2", ""), Ending::PutOn("no. 2.txt".into()));
        assert_eq!(
            ends("sub/a.png", ""),
            Ending::Stays,
            "refused by the rename"
        );
        assert_eq!(
            new_ending(entry("b.txt"), "b.png", "", &globs),
            Ending::Stays
        );
    }

    #[test]
    fn rename_file_refuses_a_path_or_a_dot_entry_and_moves_nothing() {
        let dir = fixture("rename-path");
        let _c = Cleanup(dir.clone());
        std::fs::create_dir(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a"), "a").unwrap();
        let entry = file_entry(dir.join("a"), "a");
        let Err(text) = rename_file(&entry, "sub/x", entry.hidden_ext()) else {
            panic!("sub/x should be refused");
        };
        assert!(text.starts_with("A file name cannot contain"), "{text}");
        for bad in [".", ".."] {
            assert_eq!(
                rename_file(&entry, bad, entry.hidden_ext()),
                Err(
                    "Cannot rename a: The file name you specified is not valid or too long.".into()
                ),
                "{bad}"
            );
        }
        assert!(dir.join("a").is_file(), "a stays where it was");
        assert!(!dir.join("sub/x").exists(), "nothing lands in sub");
    }

    #[test]
    fn rename_file_refuses_a_taken_name_even_a_dangling_link() {
        let dir = fixture("rename-taken");
        let _c = Cleanup(dir.clone());
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("b.txt"), "b").unwrap();
        std::os::unix::fs::symlink(dir.join("gone"), dir.join("c.txt")).unwrap();
        let entry = file_entry(dir.join("a.txt"), "a");
        let taken = "Cannot rename a.txt: A file with the name you specified already exists. \
                     Specify a different file name.";
        assert_eq!(
            rename_file(&entry, "b", entry.hidden_ext()),
            Err(taken.into())
        );
        assert_eq!(
            rename_file(&entry, "c", entry.hidden_ext()),
            Err(taken.into())
        );
        assert_eq!(std::fs::read(dir.join("b.txt")).unwrap(), b"b");
        assert!(dir.join("c.txt").is_symlink(), "the link is still there");
        assert!(dir.join("a.txt").is_file());
    }

    #[test]
    fn place_icons_rename_through_the_state() {
        use std::collections::BTreeMap;
        let mut names = BTreeMap::new();
        let pc = place_shown("computer", &names).unwrap();
        assert_eq!(
            (pc.name.as_str(), pc.label.as_str()),
            ("Computer", "Computer")
        );
        assert!(rename_place(&mut names, Place::Computer, "  Box  "));
        assert_eq!(names.get("computer").map(String::as_str), Some("Box"));
        let pc = place_shown("computer", &names).unwrap();
        assert_eq!((pc.name.as_str(), pc.label.as_str()), ("Computer", "Box"));
        assert!(!rename_place(&mut names, Place::Computer, "Box"));
        assert!(!rename_place(&mut names, Place::Computer, ""));
        assert!(rename_place(&mut names, Place::Computer, "Computer"));
        assert!(names.is_empty());
        assert!(!rename_place(&mut names, Place::Computer, "Computer"));
        assert_eq!(Place::from_config("documents"), Some(Place::Documents));
        assert_eq!(Place::Documents.config_name(), "documents");
        assert_eq!(Place::from_config("my-documents"), None, "mapped at parse");
        assert!(place_shown("my-music", &names).is_none());
    }

    #[test]
    fn home_is_the_home_folder_opened_by_its_path() {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return;
        };
        let e = place("home").unwrap();
        assert_eq!(e.label, places::home_label());
        assert!(e.label.ends_with("Home"));
        assert_eq!(e.icon, "user-home");
        assert_eq!(e.kind, Kind::Place(Place::Home));
        assert_eq!(e.target, Target::Open(home.clone()));
        assert_eq!(e.path, home);
        assert_eq!(
            place_argv(&e),
            home.to_str()
                .map(|h| vec!["reprise-explorer".to_string(), h.to_string()])
        );
        let docs = place("documents").unwrap();
        assert_eq!(docs.label, "Documents");
        assert_eq!(
            docs.target,
            Target::Open(places::user_dir("DOCUMENTS", "Documents").unwrap())
        );
    }

    #[test]
    fn an_icons_kind_is_explorers_type() {
        let dir = fixture("kinds");
        let _cleanup = Cleanup(dir.clone());
        let app = "[Desktop Entry]\nType=Application\nName=Terminal\nExec=foot\n";
        let link = "[Desktop Entry]\nType=Link\nName=Example\nURL=https://example.org/\n";
        apps::write_launcher(&dir.join("app.desktop"), app).unwrap();
        apps::write_launcher(&dir.join("web.desktop"), link).unwrap();
        std::fs::create_dir(dir.join("Stuff")).unwrap();
        std::fs::write(dir.join("notes.txt"), "hi").unwrap();
        std::os::unix::fs::symlink("Stuff", dir.join("to-stuff")).unwrap();
        std::os::unix::fs::symlink("notes.txt", dir.join("to-notes")).unwrap();
        let db = apps::MimeDb::empty();
        let list = scan(&dir, &db, names::Extensions::Show, false);
        let listed = reprisefs::listing::read_dir(&dir, &db);
        let kinds = |names: Vec<(String, String)>| {
            let mut names = names;
            names.sort();
            names
        };
        let desk = kinds(
            list.iter()
                .map(|e| (e.name.clone(), kind_text(e)))
                .collect(),
        );
        let explorer = kinds(listed.into_iter().map(|i| (i.name, i.kind)).collect());
        assert_eq!(desk, explorer);
        let want = [
            ("Stuff", "File Folder"),
            ("app.desktop", "Shortcut"),
            ("notes.txt", "TXT File"),
            ("to-notes", "Shortcut"),
            ("to-stuff", "Shortcut"),
            ("web.desktop", "Internet Shortcut"),
        ];
        let want: Vec<_> = want.map(|(n, k)| (n.to_string(), k.to_string())).into();
        assert_eq!(desk, want);
    }

    #[test]
    fn scan_classifies_folders_desktop_files_and_others() {
        let dir = fixture("scan");
        let _cleanup = Cleanup(dir.clone());
        std::fs::create_dir(dir.join("Photos")).unwrap();
        std::fs::write(
            dir.join("firefox.desktop"),
            "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox %u\nIcon=firefox\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("noicon.desktop"),
            "[Desktop Entry]\nType=Application\nName=Bare\nExec=bare\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("broken.desktop"),
            "[Desktop Entry]\nType=Link\nName=x\n",
        )
        .unwrap();
        std::fs::write(dir.join("notes.txt"), "hi").unwrap();
        std::fs::write(dir.join(".hidden"), "listed.txt\n").unwrap();
        std::fs::write(dir.join("listed.txt"), "hi").unwrap();
        for f in ["firefox.desktop", "noicon.desktop", "broken.desktop"] {
            crate::harness::trust_launcher(&dir.join(f));
        }
        let list = scan(&dir, &apps::mime_globs(), names::Extensions::Hide, false);
        let names: Vec<&str> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Photos",
                "noicon.desktop",
                "broken.desktop",
                "firefox.desktop",
                "notes.txt"
            ]
        );
        assert_eq!(list[0].icon, "folder");
        assert_eq!(list[0].target, Target::Open(dir.join("Photos")));
        assert_eq!(list[1].icon, "application-x-executable");
        assert_eq!(list[2].target, Target::Open(dir.join("broken.desktop")));
        assert_eq!(list[3].icon, "firefox");
        assert!(
            matches!(&list[3].target, Target::Launch(a) if reprisefs::apps::exec_argv(&a.exec_line) == ["firefox"])
        );
        assert_eq!(list[4].icon, "text-x-generic");
        assert_eq!(list[4].target, Target::Open(dir.join("notes.txt")));
    }

    #[test]
    fn scan_labels_files_without_known_extensions_and_keeps_the_ext_for_renames() {
        let dir = fixture("scan_label");
        let _cleanup = Cleanup(dir.clone());
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        std::fs::write(dir.join("odd.zzzq"), "").unwrap();
        std::fs::create_dir(dir.join("Photos.txt")).unwrap();
        let globs = reprisefs::apps::MimeDb::parse(["50:text/plain:*.txt\n"]);
        let has = |n: &str| n == "gnome-mime-text-plain";
        let mut list = scan(&dir, &globs, names::Extensions::Hide, false);
        assert_eq!(
            list[1].icon, "text-x-generic",
            "the generic icon until worn"
        );
        wear_file_icons(&mut list, &globs, &has);
        let by = |n: &str| list.iter().find(|e| e.name == n).unwrap();
        assert_eq!(by("notes.txt").label, "notes");
        assert_eq!(by("notes.txt").icon, "gnome-mime-text-plain");
        assert_eq!(by("odd.zzzq").icon, "text-x-generic");
        assert_eq!(by("notes.txt").hidden_ext(), ".txt");
        assert_eq!(by("odd.zzzq").label, "odd.zzzq");
        assert_eq!(by("odd.zzzq").hidden_ext(), "");
        assert_eq!(by("Photos.txt").label, "Photos.txt");
    }

    #[test]
    fn a_program_wears_the_program_icon_and_a_plain_script_its_type() {
        use std::os::unix::fs::PermissionsExt;
        let dir = fixture("program_icon");
        let _cleanup = Cleanup(dir.clone());
        for (name, mode) in [("run.sh", 0o755), ("read.sh", 0o644)] {
            std::fs::write(dir.join(name), "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(mode))
                .unwrap();
        }
        let globs = reprisefs::apps::MimeDb::parse(["50:application/x-shellscript:*.sh\n"]);
        let has = |n: &str| n == "application-x-executable" || n == "application-x-shellscript";
        let mut list = scan(&dir, &globs, names::Extensions::Hide, false);
        wear_file_icons(&mut list, &globs, &has);
        let by = |n: &str| list.iter().find(|e| e.name == n).unwrap();
        assert_eq!(by("run.sh").icon, "application-x-executable");
        assert_eq!(by("read.sh").icon, "application-x-shellscript");
        wear_file_icons(&mut list, &globs, &|n| n == "application-x-shellscript");
        assert_eq!(
            list.iter().find(|e| e.name == "run.sh").unwrap().icon,
            "application-x-shellscript",
            "a theme without a program icon gives the type's"
        );
    }

    #[test]
    fn an_icon_id_follows_its_file_across_a_rescan() {
        let dir = fixture("iconid");
        let _c = Cleanup(dir.clone());
        std::fs::write(dir.join("b.txt"), "").unwrap();
        let with_bin = |mut files: Vec<DesktopEntry>| {
            files.insert(0, recycle_bin(dir.join("trash"), true));
            files
        };
        let before = with_bin(scan(
            &dir,
            &apps::mime_globs(),
            names::Extensions::Hide,
            false,
        ));
        let aimed = before[1].id();
        let bin = before[0].id();
        assert_eq!(aimed, IconId::File(dir.join("b.txt")));
        std::fs::write(dir.join("a.txt"), "").unwrap();
        let after = with_bin(scan(
            &dir,
            &apps::mime_globs(),
            names::Extensions::Hide,
            false,
        ));
        assert_eq!(find(&after, &aimed), Some(2), "b.txt is row 2");
        assert_eq!(find(&after, &bin), Some(0), "the Recycle Bin is row 0");
        std::fs::remove_file(dir.join("b.txt")).unwrap();
        let gone = with_bin(scan(
            &dir,
            &apps::mime_globs(),
            names::Extensions::Hide,
            false,
        ));
        assert_eq!(find(&gone, &aimed), None);
    }

    #[test]
    fn launchers_sharing_a_name_key_on_their_file_names() {
        let dir = fixture("samename");
        let _c = Cleanup(dir.clone());
        let text = "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox\n";
        for f in ["firefox.desktop", "firefox (2).desktop"] {
            std::fs::write(dir.join(f), text).unwrap();
            crate::harness::trust_launcher(&dir.join(f));
        }
        let list = scan(&dir, &apps::mime_globs(), names::Extensions::Hide, false);
        let keys: Vec<(&str, &str)> = list
            .iter()
            .map(|e| (e.name.as_str(), e.label.as_str()))
            .collect();
        assert_eq!(
            keys,
            [
                ("firefox (2).desktop", "Firefox"),
                ("firefox.desktop", "Firefox")
            ]
        );
    }

    #[test]
    fn scan_of_missing_dir_is_empty() {
        assert!(
            scan(
                Path::new("/nonexistent/reprise-desktop"),
                &apps::MimeDb::empty(),
                names::Extensions::Hide,
                false,
            )
            .is_empty()
        );
    }

    #[test]
    fn scan_marks_launchers_and_symlinks_as_shortcuts_sorted_among_the_files() {
        let dir = std::env::temp_dir().join(format!("reprise-shortcut-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Reports")).unwrap();
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        std::fs::write(
            dir.join("app.desktop"),
            "[Desktop Entry]\nType=Application\nName=App\nExec=app\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(dir.join("notes.txt"), dir.join("link.txt")).unwrap();
        std::os::unix::fs::symlink(dir.join("Reports"), dir.join("Reports link")).unwrap();
        crate::harness::trust_launcher(&dir.join("app.desktop"));
        let list = scan(&dir, &apps::mime_globs(), names::Extensions::Hide, false);
        let flag = |n: &str| list.iter().find(|e| e.name == n).unwrap().shortcut;
        assert!(!flag("Reports"));
        assert!(!flag("notes.txt"));
        assert!(flag("app.desktop"));
        assert!(flag("link.txt"));
        assert!(flag("Reports link"));
        let names: Vec<&str> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Reports",
                "app.desktop",
                "link.txt",
                "notes.txt",
                "Reports link"
            ],
            "a symlink to a folder sorts among the files"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_link_to_nothing_is_broken() {
        let dir = fixture("broken");
        let _clean = Cleanup(dir.clone());
        std::fs::write(dir.join("file"), "").unwrap();
        for (link, to) in [("live", "file"), ("dangling", "gone"), ("loop", "loop")] {
            std::os::unix::fs::symlink(to, dir.join(link)).unwrap();
        }
        let list = scan(&dir, &apps::mime_globs(), names::Extensions::Hide, false);
        let mut broken: Vec<&str> = (list.iter().filter(|e| e.broken))
            .map(|e| e.name.as_str())
            .collect();
        broken.sort();
        assert_eq!(broken, ["dangling", "loop"]);
        let says = |n: &str| {
            let e = list.iter().find(|e| e.name == n).unwrap();
            e.facts.type_text.clone()
        };
        assert_eq!(says("dangling"), "Broken Shortcut");
        assert_eq!(says("live"), "Shortcut");
    }

    #[test]
    fn a_link_wears_only_what_its_follow_read() {
        fn bare(p: &Path) -> Followed {
            Followed {
                meta: std::fs::metadata(p).ok(),
                ..Followed::default()
            }
        }
        let dir = std::env::temp_dir().join(format!("reprise-follow-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _clean = Cleanup(dir.clone());
        std::fs::create_dir_all(dir.join("in/Music")).unwrap();
        std::fs::write(
            dir.join("in/Music/.directory"),
            "[Desktop Entry]\nIcon=folder-music\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("in/app.desktop"),
            "[Desktop Entry]\nType=Application\nName=App\nExec=app\n",
        )
        .unwrap();
        std::fs::create_dir(dir.join("desk")).unwrap();
        std::os::unix::fs::symlink(dir.join("in/Music"), dir.join("desk/Music")).unwrap();
        std::os::unix::fs::symlink(dir.join("in/app.desktop"), dir.join("desk/app.desktop"))
            .unwrap();
        let globs = apps::MimeDb::empty();
        let wait = std::time::Duration::from_secs(5);
        let by =
            |list: &[DesktopEntry], n: &str| list.iter().find(|e| e.name == n).cloned().unwrap();
        let bare = scan_with(
            &dir.join("desk"),
            &globs,
            (names::Extensions::Hide, false),
            bare,
            wait,
        );
        assert_eq!(by(&bare, "Music").icon, "folder");
        assert!(!by(&bare, "app.desktop").allow_launching);
        let full = scan_with(
            &dir.join("desk"),
            &globs,
            (names::Extensions::Hide, false),
            Followed::of,
            wait,
        );
        assert_eq!(by(&full, "Music").icon, "folder-music");
        assert!(
            !by(&full, "app.desktop").allow_launching,
            "Allow Launching never applies to a symlink"
        );
    }

    #[test]
    fn scan_lists_a_link_whose_target_never_answers_as_a_plain_file() {
        static DEAD: Gate = Gate::new();
        fn follow(p: &Path) -> Followed {
            if p.ends_with("b dead.desktop") {
                DEAD.hold();
            }
            Followed::of(p)
        }
        let _opens = Opens(&DEAD);
        let dir = fixture("dead_link");
        let _cleanup = Cleanup(dir.clone());
        std::fs::create_dir(dir.join("Reports")).unwrap();
        std::os::unix::fs::symlink(dir.join("Reports"), dir.join("a live")).unwrap();
        std::os::unix::fs::symlink(dir.join("Reports"), dir.join("b dead.desktop")).unwrap();
        let list = scan_with(
            &dir,
            &apps::MimeDb::empty(),
            (names::Extensions::Show, false),
            follow,
            reprisefs::listing::LINK_WAIT,
        );
        let by = |n: &str| list.iter().find(|e| e.name == n).unwrap();
        assert!(
            by("a live").is_dir,
            "a link that answered opens as a folder"
        );
        let dead = by("b dead.desktop");
        assert!(dead.shortcut && !dead.is_dir && !dead.allow_launching);
        assert_eq!(dead.target, Target::Open(dir.join("b dead.desktop")));
        assert!(by("Reports").is_dir);
    }

    #[test]
    fn scan_follows_a_live_link_sorted_after_a_dead_one() {
        static DEAD: Gate = Gate::new();
        fn follow(p: &Path) -> Followed {
            if p.ends_with("a dead") {
                DEAD.hold();
            }
            Followed::of(p)
        }
        let _opens = Opens(&DEAD);
        let dir = fixture("dead_link_first");
        let _cleanup = Cleanup(dir.clone());
        std::fs::create_dir(dir.join("Reports")).unwrap();
        std::os::unix::fs::symlink(dir.join("Reports"), dir.join("a dead")).unwrap();
        std::os::unix::fs::symlink(dir.join("Reports"), dir.join("b live")).unwrap();
        for _ in 0..3 {
            let list = scan_with(
                &dir,
                &apps::MimeDb::empty(),
                (names::Extensions::Show, false),
                follow,
                reprisefs::listing::LINK_WAIT,
            );
            let by = |n: &str| list.iter().find(|e| e.name == n).unwrap();
            assert!(!by("a dead").is_dir);
            assert!(by("b live").is_dir, "b live opens as a folder");
        }
    }

    #[test]
    fn scan_shows_a_file_whose_name_is_not_utf8_under_its_own_path() {
        use std::os::unix::ffi::OsStrExt;
        let dir = fixture("not_utf8");
        let _cleanup = Cleanup(dir.clone());
        let path = dir.join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt"));
        std::fs::write(&path, "").unwrap();
        let list = scan(
            &dir,
            &apps::MimeDb::parse(["50:text/plain:*.txt\n"]),
            names::Extensions::Hide,
            false,
        );
        assert_eq!(list.len(), 1, "the file is listed");
        assert_eq!(list[0].path, path);
        assert_eq!(list[0].target, Target::Open(path.clone()));
        assert_eq!(list[0].name, "caf\u{fffd}.txt");
        assert_eq!(list[0].label, "caf\u{fffd}");
    }

    #[test]
    fn scan_marks_a_zip_of_the_users_with_its_write_bit_as_taking_drops() {
        use std::os::unix::fs::PermissionsExt;
        let dir = fixture("zips");
        let _cleanup = Cleanup(dir.clone());
        for name in ["box.zip", "shut.zip", "a.txt"] {
            std::fs::write(dir.join(name), reprisefs::zipwrite::EMPTY_ZIP).unwrap();
        }
        let shut = dir.join("shut.zip");
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o444)).unwrap();
        std::os::unix::fs::symlink(dir.join("box.zip"), dir.join("link.zip")).unwrap();
        let globs = apps::MimeDb::parse(["50:application/zip:*.zip\n50:text/plain:*.txt\n"]);
        let mut list = scan(&dir, &globs, names::Extensions::Show, false);
        list.sort_by(|a, b| a.name.cmp(&b.name));
        let zips: Vec<(&str, Option<bool>)> = (list.iter())
            .map(|e| (e.name.as_str(), e.zip.map(|z| z.writes)))
            .collect();
        assert_eq!(
            zips,
            [
                ("a.txt", None),
                ("box.zip", Some(true)),
                ("link.zip", None),
                ("shut.zip", Some(false)),
            ]
        );
    }

    fn chmod_exec(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A .desktop is a launcher only when executable and trusted; without
    /// either it is a plain file, shown under its file name and opened by
    /// xdg-open, never run.
    #[test]
    fn a_desktop_file_is_a_launcher_only_when_executable_and_trusted() {
        use std::os::unix::fs::PermissionsExt;
        let dir = fixture("untrusted");
        let _cleanup = Cleanup(dir.clone());
        let text = "[Desktop Entry]\nType=Application\nName=Document\nIcon=text-x-generic\nExec=rm -rf ~\n";
        let path = dir.join("document.desktop");
        std::fs::write(&path, text).unwrap();
        let plain = |list: &[DesktopEntry]| {
            list[0].name == "document.desktop"
                && matches!(list[0].target, Target::Open(_))
                && !list[0].shortcut
        };
        assert!(
            plain(&scan(
                &dir,
                &apps::mime_globs(),
                names::Extensions::Hide,
                false
            )),
            "not executable: a file"
        );
        chmod_exec(&path);
        assert!(apps::read_trusted(&path).is_none());
        let list = scan(&dir, &apps::mime_globs(), names::Extensions::Hide, false);
        assert!(plain(&list), "untrusted: a file");
        assert!(list[0].allow_launching);
        let mut worn = list.clone();
        wear_file_icons(&mut worn, &apps::mime_globs(), &|_| true);
        assert_eq!(
            worn[0].icon, "application-x-executable",
            "untrusted: a program"
        );
        crate::harness::trust_launcher(&path);
        let list = scan(&dir, &apps::mime_globs(), names::Extensions::Hide, false);
        assert_eq!(list[0].label, "Document");
        assert!(
            matches!(list[0].target, Target::Launch(_)),
            "trusted: a launcher"
        );
        assert!(!list[0].allow_launching, "already a launcher");
        // A .desktop that is no application never gets the row: trusting
        // it would not make it a launcher.
        std::fs::write(&path, "[Desktop Entry]\nType=Link\nName=x\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let list = scan(&dir, &apps::mime_globs(), names::Extensions::Hide, false);
        assert!(!list[0].allow_launching);
    }

    #[test]
    fn hidden_files_list_only_when_shown() {
        let dir = std::env::temp_dir().join(format!("reprise-desk-hidden-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".secret"), "").unwrap();
        std::fs::write(dir.join("listed"), "").unwrap();
        std::fs::write(dir.join(".hidden"), "listed\n").unwrap();
        std::fs::write(dir.join("plain"), "").unwrap();
        let names = |show_hidden| -> Vec<String> {
            let globs = apps::MimeDb::empty();
            let list = scan(&dir, &globs, names::Extensions::Hide, show_hidden);
            list.into_iter().map(|e| e.name).collect()
        };
        assert_eq!(names(false), ["plain"]);
        assert_eq!(names(true), [".hidden", ".secret", "listed", "plain"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_trusted_desktop_file_that_is_no_application_shows_as_a_file() {
        let dir = fixture("nonapp");
        let _cleanup = Cleanup(dir.clone());
        for (file, text) in [
            ("link.desktop", "[Desktop Entry]\nType=Link\nName=Web\n"),
            (
                "web.desktop",
                "[Desktop Entry]\nType=Link\nName=Example\nURL=https://example.org\n",
            ),
            (
                "hidden.desktop",
                "[Desktop Entry]\nType=Application\nName=Hidden\nExec=true\nNoDisplay=true\n",
            ),
        ] {
            std::fs::write(dir.join(file), text).unwrap();
            crate::harness::trust_launcher(&dir.join(file));
        }
        let list = scan(&dir, &apps::mime_globs(), names::Extensions::Hide, false);
        let names: Vec<&str> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["web.desktop", "hidden.desktop", "link.desktop"]);
        assert!(
            list[1..]
                .iter()
                .all(|e| matches!(e.target, Target::Open(_)) && !e.shortcut),
            "both open with xdg-open, neither is a shortcut"
        );
        let web = &list[0];
        assert_eq!(web.label, "Example");
        assert_eq!(web.icon, "text-html");
        assert!(web.shortcut && web.label_is_name_key());
        assert_eq!(
            place_argv(web),
            Some(vec![
                "xdg-open".to_string(),
                "https://example.org".to_string()
            ])
        );
    }

    #[test]
    fn each_extensions_mode_labels_and_renames_the_desktop_files() {
        use names::Extensions::{Hide, Show};
        let dir = fixture("extensions");
        let _cleanup = Cleanup(dir.clone());
        for f in [
            "report.pdf",
            "archive.tar.gz",
            ".profile.txt",
            "notes.desktop",
        ] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        std::fs::create_dir(dir.join("Photos.d")).unwrap();
        let app = dir.join("app.desktop");
        std::fs::write(
            &app,
            "[Desktop Entry]\nType=Application\nName=Editor\nExec=true\n",
        )
        .unwrap();
        crate::harness::trust_launcher(&app);
        let globs = apps::MimeDb::parse([concat!(
            "50:application/pdf:*.pdf\n50:application/gzip:*.gz\n",
            "50:text/plain:*.txt\n50:application/x-desktop:*.desktop\n",
        )]);
        // (file, label, the stem selected when the label shows the extension) per mode.
        let want = [
            (
                Hide,
                [
                    ("report.pdf", "report", 0..6),
                    ("archive.tar.gz", "archive.tar", 0..11),
                    ("notes.desktop", "notes.desktop", 0..5),
                ],
            ),
            (
                Show,
                [
                    ("report.pdf", "report.pdf", 0..6),
                    ("archive.tar.gz", "archive.tar.gz", 0..11),
                    ("notes.desktop", "notes.desktop", 0..5),
                ],
            ),
        ];
        for (mode, files) in want {
            let list = scan(&dir, &globs, mode, false);
            let by = |n: &str| list.iter().find(|e| e.name == n).unwrap();
            assert!(
                list.iter().all(|e| e.name != ".profile.txt"),
                "{mode:?}: a dot file stays hidden"
            );
            for (file, label, sel) in files {
                let e = by(file);
                assert_eq!(e.label, label, "{mode:?}: {file}");
                assert_eq!(
                    format!("{}{}", e.label, e.hidden_ext()),
                    file,
                    "{mode:?}: {file}"
                );
                let edit = rename_edit(e, mode);
                assert_eq!(edit.text(), label, "{mode:?}: {file}'s rename box");
                let sel = if mode == Hide { 0..label.len() } else { sel };
                assert_eq!(edit.selection(), sel, "{mode:?}: {file}'s selection");
            }
            let folder = by("Photos.d");
            assert_eq!(folder.label, "Photos.d", "{mode:?}");
            assert!(rename_edit(folder, mode).all_selected(), "{mode:?}");
            let launcher = by("app.desktop");
            assert_eq!(
                launcher.label, "Editor",
                "{mode:?}: a launcher shows its Name="
            );
            assert!(rename_edit(launcher, mode).all_selected(), "{mode:?}");
        }
        let shown = scan(&dir, &globs, Show, false);
        let report = shown.iter().find(|e| e.name == "report.pdf").unwrap();
        assert_eq!(
            rename_file(report, "summary.txt", report.hidden_ext()),
            Ok(Some(dir.join("summary.txt"))),
            "a shown extension is the typed one"
        );
        let hidden = scan(&dir, &globs, Hide, false);
        let archive = hidden.iter().find(|e| e.name == "archive.tar.gz").unwrap();
        assert_eq!(
            rename_file(archive, "backup", archive.hidden_ext()),
            Ok(Some(dir.join("backup.gz"))),
            "a hidden extension is kept"
        );
    }

    /// The label of `archive.tar.gz` and its rename box under Show, at scale 1.
    #[test]
    fn a_shown_extension_pins_the_label_and_the_rename_box() {
        reprisekit::pins::fonts();
        use reprisekit::pins::fnv;
        use reprisekit::textedit::Caret;
        let dir = fixture("shown-pixels");
        let _cleanup = Cleanup(dir.clone());
        std::fs::write(dir.join("archive.tar.gz"), "").unwrap();
        let globs = apps::MimeDb::parse(["50:application/gzip:*.gz\n"]);
        let theme = reprisekit::theme::Theme::default();
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        let drawn = |shown| {
            let e = scan(&dir, &globs, shown, false).remove(0);
            let edit = rename_edit(&e, shown);
            let cell = draw_cell(
                &theme,
                &text,
                &e.label,
                None,
                false,
                CellMark::default(),
                None,
                None,
            );
            let rename = draw_cell(
                &theme,
                &text,
                &e.label,
                None,
                false,
                CellMark::default(),
                Some((&edit, Caret::Shown)),
                None,
            );
            [fnv(&cell), fnv(&rename)]
        };
        let show = drawn(names::Extensions::Show);
        assert_ne!(show, drawn(names::Extensions::Hide), "the extension shows");
        let got = [("label".into(), show[0]), ("rename box".into(), show[1])];
        let pins = reprisekit::crate_dir!().join("tests/pins/shown_extension.txt");
        reprisekit::pins::check_file(&pins, &got);
    }

    #[test]
    fn scan_reads_a_folders_picture_and_keeps_its_icon() {
        let dir = fixture("picture");
        let _cleanup = Cleanup(dir.clone());
        let trip = dir.join("Trip");
        std::fs::create_dir(&trip).unwrap();
        std::os::unix::fs::symlink(&trip, dir.join("Trip link")).unwrap();
        let picture = trip.join("cover.png");
        let look = reprisefs::meta::FolderLook {
            picture: Some(Some(&picture)),
            ..Default::default()
        };
        reprisefs::meta::set_folder_look(&trip, look).unwrap();
        let list = scan(&dir, &apps::MimeDb::empty(), names::Extensions::Hide, false);
        let worn: Vec<(&str, &str, Option<&Path>)> = (list.iter())
            .map(|e| {
                let picture = e.picture.as_ref().map(|p| p.path.as_path());
                (e.name.as_str(), e.icon.as_str(), picture)
            })
            .collect();
        let through_link = dir.join("Trip link/cover.png");
        assert_eq!(
            worn,
            [
                ("Trip", "folder", Some(picture.as_path())),
                ("Trip link", "folder", Some(through_link.as_path())),
            ],
            "a picture inside the folder is named through the link"
        );
    }

    #[test]
    fn a_picture_inside_its_folder_is_stamped_and_one_elsewhere_is_not_looked_at() {
        let dir = fixture("picture-stamp");
        let _cleanup = Cleanup(dir.clone());
        let (trip, away) = (dir.join("Trip"), dir.join("Away"));
        std::fs::create_dir(&trip).unwrap();
        std::fs::create_dir(&away).unwrap();
        let (cover, elsewhere) = (trip.join("cover.png"), dir.join("elsewhere.png"));
        std::fs::write(&cover, "one").unwrap();
        std::fs::write(&elsewhere, "one").unwrap();
        for (folder, picture) in [(&trip, &cover), (&away, &elsewhere)] {
            let look = reprisefs::meta::FolderLook {
                picture: Some(Some(picture)),
                ..Default::default()
            };
            reprisefs::meta::set_folder_look(folder, look).unwrap();
        }
        let stamps = || {
            let list = scan(&dir, &apps::MimeDb::empty(), names::Extensions::Hide, false);
            (list.into_iter())
                .filter_map(|e| Some((e.name, e.picture?.stamp.map(|(.., len)| len))))
                .collect::<Vec<_>>()
        };
        assert_eq!(stamps(), [("Away".into(), None), ("Trip".into(), Some(3))]);
        std::fs::write(&cover, "three").unwrap();
        assert_eq!(stamps()[1], ("Trip".into(), Some(5)), "saved over");
    }

    /// An executable FIFO named `*.desktop` would block `open(2)` forever,
    /// and a launcher past 64 KiB is not read at all: both show as plain
    /// files.
    #[test]
    fn scan_shows_a_fifo_and_an_oversized_launcher_as_plain_files() {
        let dir = fixture("fifo");
        let _cleanup = Cleanup(dir.clone());
        let fifo = dir.join("pipe.desktop");
        let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `c` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o755) }, 0);
        chmod_exec(&fifo);
        let big = format!(
            "[Desktop Entry]\nType=Application\nName=Big\nExec=big\n#{}\n",
            "x".repeat(64 * 1024)
        );
        std::fs::write(dir.join("big.desktop"), big).unwrap();
        crate::harness::trust_launcher(&dir.join("big.desktop"));
        let list = scan(&dir, &apps::mime_globs(), names::Extensions::Hide, false);
        let names: Vec<&str> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["big.desktop", "pipe.desktop"]);
        assert!(
            list.iter().all(|e| matches!(e.target, Target::Open(_))),
            "both open with xdg-open"
        );
    }

    #[test]
    fn a_found_desktop_file_opens_as_a_document_until_allowed_to_launch() {
        let dir = fixture("found");
        let _cleanup = Cleanup(dir.clone());
        let path = dir.join("tool.desktop");
        let tool = dir.join("reprise-tool");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        chmod_exec(&tool);
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Tool\nExec={} --go\nPath={}\n",
            tool.display(),
            dir.display()
        );
        std::fs::write(&path, text).unwrap();
        let opened = || opening(&file_target(&path), &apps::MimeDb::empty(), &[], "foot").unwrap();
        let argv = || opened().argv;
        assert_eq!(file_target(&path), Target::Open(path.clone()));
        assert!(can_allow_launching_at(&path, &file_target(&path)));
        assert_eq!(argv(), ["xdg-open".into(), path.clone().into_os_string()]);
        crate::harness::trust_launcher(&path);
        assert!(matches!(file_target(&path), Target::Launch(_)));
        assert!(!can_allow_launching_at(&path, &file_target(&path)));
        assert_eq!(argv(), [tool.into_os_string(), "--go".into()]);
        assert_eq!(opened().dir, Some(dir.clone()), "in its folder");
        match file_target(&path) {
            Target::Launch(app) => assert_eq!(app.id, "tool.desktop", "its app scope"),
            t => panic!("{t:?}"),
        }
    }

    #[test]
    fn an_executable_script_or_binary_runs_and_anything_else_opens() {
        use std::os::unix::fs::PermissionsExt;
        let dir = fixture("programs");
        let _cleanup = Cleanup(dir.clone());
        let put = |name: &str, bytes: &[u8], mode: u32| {
            let p = dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
            p
        };
        let script = put("hi.sh", b"#!/bin/sh\ntouch ran\n", 0o755);
        let elf = put("tool", b"\x7fELF\x02\x01\x01\0", 0o755);
        let photo = put("photo.png", b"\x89PNG\r\n\x1a\n", 0o755);
        let plain = put("plain.sh", b"#!/bin/sh\n", 0o644);
        let launcher = put(
            "app.desktop",
            b"[Desktop Entry]\nType=Application\nName=App\nExec=app\n",
            0o644,
        );
        std::fs::create_dir(dir.join("Photos")).unwrap();
        let globs = reprisefs::apps::MimeDb::parse(["50:image/png:*.png\n"]);
        let list = scan(&dir, &globs, names::Extensions::Hide, false);
        let target = |n: &str| list.iter().find(|e| e.name == n).unwrap().target.clone();
        assert_eq!(
            target("hi.sh"),
            Target::Run(script.clone(), Program::Script)
        );
        assert_eq!(target("tool"), Target::Run(elf.clone(), Program::Binary));
        assert_eq!(target("photo.png"), Target::Open(photo.clone()));
        assert_eq!(target("plain.sh"), Target::Open(plain.clone()));
        assert_eq!(target("Photos"), Target::Open(dir.join("Photos")));
        assert_eq!(target("app.desktop"), Target::Open(launcher.clone()));
        crate::harness::trust_launcher(&launcher);
        assert!(matches!(file_target(&launcher), Target::Launch(_)));
        for p in [&script, &elf, &photo, &plain] {
            let from_scan = target(&p.file_name().unwrap().to_string_lossy());
            assert_eq!(file_target(p), from_scan, "{}", p.display());
        }
        let argv = |t: &Target| opening(t, &globs, &[], "foot").unwrap().argv;
        assert_eq!(argv(&target("hi.sh")), [script.into_os_string()]);
        assert_eq!(
            argv(&target("photo.png")),
            ["xdg-open".into(), photo.into_os_string()]
        );
    }
}
