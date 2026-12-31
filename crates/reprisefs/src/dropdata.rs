//! What a drag from another program carries: the mime type to ask for, the files and web links
//! decoded from its bytes, and the `Type=Link` file a dropped link becomes. Plain text is refused.
//! [`portal_files`] trades a document portal key ([`FILE_TRANSFER`]).

use reprisebus::filetransfer::{self, FileTransfer};
use reprisebus::mutex::lock;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// A browser's link: `url\ntitle` pairs, in UTF-16 from Firefox and Chromium.
pub const MOZ_URL: &str = "text/x-moz-url";
/// One URI per line (`\r\n`-terminated), `#` lines are comments.
pub const URI_LIST: &str = "text/uri-list";
pub const FILE_TRANSFER: &str = "application/vnd.portal.filetransfer";
/// Offered, never sent, by a drag whose URI list names the files themselves: Reprise's own drags,
/// and every drag the compositor sees a program outside a sandbox start (it takes the mime off a
/// sandboxed program's drag).
pub const HOST_FILES: &str = "application/x-reprise-host-files";
/// Offered, never sent, by every drag and clipboard selection the compositor sees a sandboxed
/// program make (it takes the mime off any other program's): its file list names host files
/// only in documents the document portal lends that program ([`all_lent`]).
pub const SANDBOXED: &str = "application/x-reprise-sandboxed";
/// Offered beside [`SANDBOXED`], never sent, as `<this><app id>`: the app id the document portal
/// lends that program documents under, when the compositor knows it ([`Mark`]).
pub const SANDBOXED_APP: &str = "application/x-reprise-sandboxed-app;";

/// Where the compositor puts a drag over a task button on the surface of the window that takes
/// it: outside the surface, where no pointer over the window can be.
pub const TASK_BUTTON_POINT: (i32, i32) = (-1, -1);
/// Offered by a drag whose files are written after it starts, as a copy out of a compressed
/// folder: read as this, its URI list comes at once, while its [`URI_LIST`] waits until the files
/// are there. A Reprise target reads such a drop for up to [`STAGED_WAIT`].
pub const STAGED: &str = "application/x-reprise-staged";
/// A drag of Recycle Bin items: their `files/` paths as a URI list, offered alone and as a move
/// only, so no program but Reprise, whose move restores them, takes them as a plain rename.
pub const BIN_FILES: &str = "application/x-reprise-bin-files";
/// How long a Reprise target waits for the files of a [`STAGED`] drag.
pub const STAGED_WAIT: std::time::Duration = std::time::Duration::from_secs(300);

/// The form most file managers use: `copy` or `cut` on its own
/// line, then the `file://` URIs joined with `\n`.
pub const GNOME_FILES: &str = "x-special/gnome-copied-files";
pub const TEXT_UTF8: &str = "text/plain;charset=utf-8";
pub const FILE_MIMES: [&str; 3] = [URI_LIST, GNOME_FILES, TEXT_UTF8];

/// The types a target reads files or links from, never text, and the marker that says whether
/// it moves them: what [`SANDBOXED`] holds to the sandbox rules.
pub const FILE_TYPES: [&str; 7] =
    [URI_LIST, BIN_FILES, GNOME_FILES, MOZ_URL, FILE_TRANSFER, STAGED, crate::fileclip::KDE_CUT];

pub fn is_file_type(mime: &str) -> bool {
    FILE_TYPES.contains(&mime)
}

pub fn names_files<S: AsRef<str>>(offered: &[S]) -> bool {
    offered.iter().any(|m| is_file_type(m.as_ref()))
}

/// `javascript:`, `about:` or a program's own scheme makes no link file.
const LINK_SCHEMES: [&str; 3] = ["http", "https", "ftp"];

pub const LINK_NAME_MAX: usize = 200;

pub fn is_web_url(url: &str) -> bool {
    url.split_once(':')
        .is_some_and(|(scheme, _)| LINK_SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()))
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dropped {
    File(PathBuf),
    Url {
        url: String,
        title: Option<String>,
    },
    /// Whole, under a clean file name ([`crate::dragpicture`]).
    Picture {
        name: String,
        bytes: std::sync::Arc<[u8]>,
    },
}

/// It offers the portal key and is not marked [`HOST_FILES`]: a sandboxed program's URI list names
/// paths inside its sandbox.
pub fn through_portal<S: AsRef<str>>(offered: &[S]) -> bool {
    let has = |mime| offered.iter().any(|m| m.as_ref() == mime);
    has(FILE_TRANSFER) && !has(HOST_FILES)
}

pub const HTML: &str = "text/html";

pub fn sandboxed<S: AsRef<str>>(offered: &[S]) -> bool {
    offered.iter().any(|m| m.as_ref() == SANDBOXED)
}

/// Who a browser hands out files or links for ([`from_browser`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browser {
    /// A file of the browser's own, as a finished download: copied unless asked to move.
    Download,
    /// Perhaps a web page, which can name any file here: only ever copied.
    Page,
}

/// Firefox's, for a file of its own. It lets no page offer this type.
const MOZ_FILE: &str = "application/x-moz-file";

/// By the types a browser offers beside its files. [`MOZ_URL`] says nothing: Qt offers it too.
/// Chromium passes no `file:` address of a page on.
pub fn from_browser<S: AsRef<str>>(offered: &[S]) -> Option<Browser> {
    let of = |types: &str| offered.iter().any(|m| m.as_ref().starts_with(types));
    let firefox = of("application/x-moz-");
    let own = offered.iter().any(|m| m.as_ref() == MOZ_FILE);
    match names_files(offered) {
        true if firefox && !own => Some(Browser::Page),
        true if firefox || of("chromium/") => Some(Browser::Download),
        _ => None,
    }
}

pub fn staged<S: AsRef<str>>(offered: &[S]) -> bool {
    offered.iter().any(|m| m.as_ref() == STAGED)
}

/// Who made a drag or selection, as the compositor marks its types.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    Host,
    /// With the app id the document portal lends it documents under, when known.
    Sandboxed(Option<String>),
}

impl Mark {
    pub fn of<S: AsRef<str>>(offered: &[S]) -> Mark {
        if !sandboxed(offered) {
            return Mark::Host;
        }
        let app = (offered.iter())
            .filter_map(|m| m.as_ref().strip_prefix(SANDBOXED_APP))
            .find(|app| portal_app_valid(app));
        Mark::Sandboxed(app.map(str::to_string))
    }

    pub fn sandboxed(&self) -> bool {
        matches!(self, Mark::Sandboxed(_))
    }

    pub fn app(&self) -> Option<&str> {
        match self {
            Mark::Sandboxed(app) => app.as_deref(),
            Mark::Host => None,
        }
    }

    /// An app id the document portal could not name is left out.
    pub fn types(&self) -> Vec<String> {
        let Mark::Sandboxed(app) = self else {
            return Vec::new();
        };
        let app = app.as_deref().filter(|a| portal_app_valid(a));
        std::iter::once(SANDBOXED.to_string())
            .chain(app.map(|a| format!("{SANDBOXED_APP}{a}")))
            .collect()
    }
}

/// KDE's mark on a copy that holds a password.
pub const SECRET_HINT: &str = "x-kde-passwordManagerHint";
/// The marks on a secret copy, each with the value that says that it is none after all.
/// Wine on X11 passes on every one but KDE's.
const SECRET_MARKS: [(&str, Option<&[u8]>); 4] = [
    (SECRET_HINT, Some(b"public")),
    ("CanIncludeInClipboardHistory", Some(&[1, 0, 0, 0])),
    ("ExcludeClipboardContentFromMonitorProcessing", None),
    ("Clipboard Viewer Ignore", None),
];

/// Those of the marks on a secret copy that `offered` holds.
pub fn secret_marks<S: AsRef<str>>(offered: &[S]) -> impl Iterator<Item = &'static str> {
    (SECRET_MARKS.into_iter().map(|(m, _)| m)).filter(|m| offered.iter().any(|o| o.as_ref() == *m))
}

/// A copy may be marked and still no secret: only the marks' values, which take a read, tell.
pub fn marked_secret<S: AsRef<str>>(offered: &[S]) -> bool {
    secret_marks(offered).next().is_some()
}

/// Whether `value` of `mark` says that the copy is no secret. An empty or unknown one does not.
pub fn unmarks_secret(mark: &str, value: &[u8]) -> bool {
    SECRET_MARKS.contains(&(mark, Some(value.trim_ascii())))
}

pub fn is_mark(mime: &str) -> bool {
    mime == SANDBOXED || mime.starts_with(SANDBOXED_APP)
}

/// Mark `offered` with `mark`'s types, taking any mark the program offered itself off.
pub fn mark_sandboxed(offered: &mut Vec<String>, mark: &Mark) {
    offered.retain(|m| !is_mark(m));
    offered.extend(mark.types());
}

/// Whether `id` can name an app under the document portal's `by-app`: a Flatpak app id
/// ([`crate::flatpak::valid_app_id`]) or a snap's `snap.<instance name>`.
fn portal_app_valid(id: &str) -> bool {
    match id.strip_prefix("snap.") {
        Some(name) => {
            (1..=64).contains(&name.len())
                && (name.bytes())
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        }
        None => crate::flatpak::valid_app_id(id),
    }
}

/// Where the document portal exports the files it grants sandboxed programs.
pub fn document_root() -> PathBuf {
    #[cfg(test)]
    if let Some(root) = DOCUMENT_ROOT.with_borrow(Clone::clone) {
        return root;
    }
    let runtime = reprisexdg::runtime_dir()
        .unwrap_or_else(|| format!("/run/user/{}", rustix::process::getuid().as_raw()).into());
    runtime.join("doc")
}

#[cfg(test)]
thread_local! {
    /// Tests: the [`document_root`] on this thread.
    pub(crate) static DOCUMENT_ROOT: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Where a Flatpak sandbox has the [`document_root`]: `$XDG_RUNTIME_DIR/doc` is a link to it there,
/// which GTK resolves before it lists a file.
const SANDBOX_DOCUMENTS: &str = "/run/flatpak/doc";

/// `path`, which a sandboxed program listed, as the session has it.
fn in_session(root: &Path, path: &Path) -> PathBuf {
    match path.strip_prefix(SANDBOX_DOCUMENTS) {
        Ok(rel) => root.join(rel),
        Err(_) => path.to_path_buf(),
    }
}

/// `path`, which a sandboxed program listed, as the session has it. None unless it lies inside one
/// document (`<id>/<name>` or below), not in a `by-app` view: a host file it can name lies there.
pub fn portal_exported(path: &Path) -> Option<PathBuf> {
    let root = document_root();
    Some(in_session(&root, path)).filter(|p| exported_below(&root, p))
}

/// By the path's text alone.
fn exported_below(root: &Path, path: &Path) -> bool {
    use std::path::Component;
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    rel.components().count() >= 2
        && rel.components().all(|c| matches!(c, Component::Normal(_)))
        && rel.components().next() != Some(Component::Normal(OsStr::new("by-app")))
}

/// [`exported_below`], and opens with no link on the way. The open can wait on the mount.
fn exported_unlinked(root: &Path, path: &Path) -> bool {
    exported_below(root, path) && open_unlinked_below(root, path, libc::O_PATH).is_ok()
}

/// `path`, which `app` listed, as the session has it: read this one. None unless the portal lends
/// `app` its document and no link is on the way. Can wait on the portal's mount.
pub fn lent_unlinked(root: &Path, app: Option<&str>, path: &Path) -> Option<PathBuf> {
    let app = app.filter(|a| portal_app_valid(a))?;
    let path = in_session(root, path);
    let doc = path.strip_prefix(root).ok()?.components().next()?;
    let view = root.join("by-app").join(app).join(doc);
    let lent =
        exported_unlinked(root, &path) && open_unlinked_below(root, &view, libc::O_PATH).is_ok();
    lent.then_some(path)
}

/// Each of `paths` as [`lent_unlinked`] gives it; None when one is not lent, or none came.
pub fn all_lent(root: &Path, app: Option<&str>, paths: &[PathBuf]) -> Option<Vec<PathBuf>> {
    let lent: Option<Vec<PathBuf>> = paths.iter().map(|p| lent_unlinked(root, app, p)).collect();
    lent.filter(|l| !l.is_empty())
}

/// Below `root` (the [`document_root`]) it follows no link, the last step included, as a sandboxed
/// program lays out what is there. Anywhere else it is a plain open.
pub fn open_unlinked_below(root: &Path, path: &Path, flags: libc::c_int) -> io::Result<OwnedFd> {
    use crate::ops::at::{c_path, cwd, open_at, open_resolved};
    use std::os::fd::AsFd;
    let Ok(rel) = path.strip_prefix(root) else {
        return open_at(cwd(), &c_path(path)?, flags);
    };
    let held = open_at(cwd(), &c_path(root)?, libc::O_PATH | libc::O_DIRECTORY)?;
    let resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS;
    // `rel` is empty for the root itself.
    open_resolved(held.as_fd(), &c_path(&Path::new(".").join(rel))?, flags, resolve)
}

/// What a document portal key stood for ([`keep_keyed`]).
static KEYED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Stands before the sources of an Explorer job in place of `--` when a key brought them, so that
/// its process keeps them too ([`keep_keyed`]).
pub const KEYED_SOURCES: &str = "--keyed";

/// From here on this process opens `paths` through no link ([`unlinked_root`]).
pub fn keep_keyed(paths: &[PathBuf]) {
    lock(&KEYED).extend(paths.iter().cloned());
}

pub fn keyed(path: &Path) -> bool {
    lock(&KEYED).contains(path)
}

/// Where the way to `path` starts to follow no link: a sandboxed program that named it may put one
/// in place of a folder it can write to at any time. None for a path that no such program named.
pub(crate) fn unlinked_root(path: &Path) -> Option<PathBuf> {
    (path.starts_with(document_root()) || keyed(path)).then(|| named_root(path))
}

/// [`unlinked_root`] of a path that a sandboxed program did name.
fn named_root(path: &Path) -> PathBuf {
    let documents = document_root();
    match path.starts_with(&documents) {
        true => documents,
        false => keyed_root(std::env::var_os("HOME").map(PathBuf::from), path),
    }
}

/// Whether a link lies on the way to `path`, which a sandboxed program named, at this moment.
pub fn behind_link(path: &Path) -> bool {
    let opened = open_unlinked_below(&named_root(path), path, libc::O_PATH);
    opened.is_err_and(|e| e.raw_os_error() == Some(libc::ELOOP))
}

/// The portal names a file of the sandbox's own folders below `home` as the session has it, which
/// can lie behind a link (`/home` to `/var/home`). Any other path it gives holds no link.
fn keyed_root(home: Option<PathBuf>, path: &Path) -> PathBuf {
    home.filter(|h| path.starts_with(h)).unwrap_or_else(|| "/".into())
}

/// The files the document portal key in `bytes` stands for, kept from here on ([`keep_keyed`]). An
/// error when a link lies on the way to one, or none came. Blocks on the bus and on their drives.
pub fn portal_files(bytes: &[u8]) -> io::Result<Vec<PathBuf>> {
    let no_portal = || io::Error::other("no file transfer portal");
    traded(&filetransfer::shared().ok_or_else(no_portal)?, bytes)
}

fn traded(portal: &FileTransfer, bytes: &[u8]) -> io::Result<Vec<PathBuf>> {
    let no_key = || io::Error::other("no file transfer key");
    let key = filetransfer::decode_key(bytes).ok_or_else(no_key)?;
    let files = portal.retrieve(&key).map_err(io::Error::other)?;
    if files.is_empty() {
        return Err(io::Error::other("the file transfer brought no files"));
    }
    keep_keyed(&files);
    match files.iter().any(|f| behind_link(f)) {
        true => Err(io::Error::other("a link lies on the way to a file of the transfer")),
        false => Ok(files),
    }
}

/// Whether no file is named, as the document portal lends none by a link.
pub fn web_only(items: &[Dropped]) -> bool {
    !(items.iter()).any(|d| matches!(d, Dropped::File(_)))
}

/// For a failure's words: a picture is copied, a link becomes a shortcut.
pub fn made_by(links: &[Dropped]) -> crate::ops::DropOp {
    match links.iter().any(|d| matches!(d, Dropped::Picture { .. })) {
        true => crate::ops::DropOp::Copy,
        false => crate::ops::DropOp::Shortcut,
    }
}

/// [`all_lent`] of a drop that holds files only.
pub fn items_lent(root: &Path, app: Option<&str>, items: &[Dropped]) -> Option<Vec<Dropped>> {
    let file = |d: &Dropped| match d {
        Dropped::File(p) => Some(p.clone()),
        Dropped::Url { .. } | Dropped::Picture { .. } => None,
    };
    let paths: Option<Vec<PathBuf>> = items.iter().map(file).collect();
    Some(all_lent(root, app, &paths?)?.into_iter().map(Dropped::File).collect())
}

/// The mime type to read a drag as, best first: a browser's link, which names the page, files
/// through the portal ([`through_portal`]), then a URI list. None refuses the drag. Qt on X11
/// offers [`MOZ_URL`] beside every URI list, a file manager's drag included, so [`MOZ_URL`] makes a
/// link only when the drag offers no URI list or also carries [`HTML`], as every browser's link
/// drag does.
pub fn pick_mime<S: AsRef<str>>(offered: &[S]) -> Option<&'static str> {
    let has = |mime| offered.iter().any(|m| m.as_ref() == mime);
    if has(MOZ_URL) && (!has(URI_LIST) || has(HTML)) {
        Some(MOZ_URL)
    } else if through_portal(offered) {
        Some(FILE_TRANSFER)
    } else if has(URI_LIST) {
        Some(URI_LIST)
    } else {
        has(BIN_FILES).then_some(BIN_FILES)
    }
}

pub fn is_link_mime(mime: &str) -> bool {
    mime == MOZ_URL
}

pub fn decode(mime: &str, bytes: &[u8]) -> Vec<Dropped> {
    if mime == MOZ_URL {
        let text = utf16_or_utf8(bytes);
        let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
        lines
            .chunks(2)
            .filter_map(|pair| {
                let title =
                    pair.get(1).map(|t| t.trim()).filter(|t| !t.is_empty()).map(str::to_string);
                entry(pair[0].trim(), title)
            })
            .collect()
    } else {
        String::from_utf8_lossy(bytes)
            .split('\n')
            .map(|l| l.trim_end_matches('\r').trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| entry(l, None))
            .collect()
    }
}

/// None for a mime a drag of files does not offer ([`FILE_MIMES`]). The `copy`/`cut` form says
/// `copy`: a target that moves the files does the move itself. The text form leaves out a path that
/// is not UTF-8 or holds a line break, and is not offered when none is left.
pub fn encode_files(paths: &[PathBuf], mime: &str) -> Option<Vec<u8>> {
    let uris = || paths.iter().map(|p| format!("file://{}", crate::trash::percent_encode(p)));
    match mime {
        URI_LIST | BIN_FILES => Some(uris().map(|u| u + "\r\n").collect::<String>().into_bytes()),
        GNOME_FILES => Some(
            std::iter::once("copy".to_string())
                .chain(uris())
                .collect::<Vec<_>>()
                .join("\n")
                .into_bytes(),
        ),
        TEXT_UTF8 => {
            let text: Vec<&str> =
                paths.iter().filter_map(|p| p.to_str()).filter(|p| !p.contains('\n')).collect();
            (!text.is_empty()).then(|| text.join("\n").into_bytes())
        }
        _ => None,
    }
}

const WEB_SCHEMES: [&str; 5] = ["http", "https", "ws", "wss", "ftp"];

/// The host the web address `uri` leads to, as a browser reads it: past a user name and its `@`,
/// before a port, with `\` for `/` and any number of slashes, tabs and line breaks dropped. None for
/// another scheme's link, whose first part is no host (`steam://run/440`).
pub fn uri_host(uri: &str) -> Option<String> {
    let uri = uri.replace(['\t', '\n', '\r'], "");
    let (scheme, rest) = uri.trim().split_once(':')?;
    (WEB_SCHEMES.iter()).find(|s| scheme.eq_ignore_ascii_case(s))?;
    let rest = rest.trim_start_matches(['/', '\\']);
    let authority = rest.split(['/', '\\', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let port = host.rfind(':').filter(|&i| {
        let digits = host[i + 1..].bytes().all(|b| b.is_ascii_digit());
        digits && !host[i..].contains(']')
    });
    let host = &host[..port.unwrap_or(host.len())];
    (!host.is_empty()).then(|| host.to_string())
}

/// From a `file:///p`, `file://localhost/p` or `file:/p` URI; None for another scheme or host.
pub fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let (host, path) = file_uri_parts(uri)?;
    if !is_this_computer(host) || path.is_empty() {
        return None;
    }
    let bytes = crate::trash::percent_decode(path);
    Some(PathBuf::from(OsStr::from_bytes(&bytes)))
}

/// The SMB address of what a `file://host/share` URI of another computer names; None for any other.
pub fn file_uri_share(uri: &str) -> Option<String> {
    let (host, path) = file_uri_parts(uri)?;
    (!is_this_computer(host)).then(|| format!("smb://{host}{path}"))
}

/// A `file:` URI's host, empty when it names none, and its path with the escapes in.
fn file_uri_parts(uri: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = uri.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    match rest.strip_prefix("//") {
        Some(rest) => Some(rest.split_at(rest.find('/').unwrap_or(rest.len()))),
        None => rest.starts_with('/').then_some(("", rest)),
    }
}

/// Whether the host of a `file:` address names this computer; an empty one does.
pub(crate) fn is_this_computer(host: &str) -> bool {
    host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || std::fs::read_to_string("/proc/sys/kernel/hostname")
            .is_ok_and(|own| own.trim().eq_ignore_ascii_case(host))
}

fn entry(uri: &str, title: Option<String>) -> Option<Dropped> {
    if let Some(path) = file_uri_path(uri) {
        return Some(Dropped::File(path));
    }
    if !is_web_url(uri) {
        return None;
    }
    Some(Dropped::Url { url: uri.to_string(), title })
}

/// UTF-16LE when it starts with its byte order mark or its second byte is zero (ASCII in UTF-16),
/// else UTF-8. A trailing NUL goes.
fn utf16_or_utf8(bytes: &[u8]) -> String {
    let bom = bytes.starts_with(&[0xFF, 0xFE]);
    let text = if bom || (bytes.len() >= 2 && bytes[1] == 0 && bytes[0] != 0) {
        let body = if bom { &bytes[2..] } else { bytes };
        let units: Vec<u16> =
            body.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.trim_end_matches('\0').to_string()
}

/// The name of the link file for `url`: its page's `title`, else its host ([`clean_name`]). Firefox
/// gives a link without words its address as the title.
pub fn link_name(url: &str, title: Option<&str>) -> String {
    let host = || {
        let rest = url.split_once("://")?.1;
        let host = rest.split(['/', '?', '#']).next()?;
        let host = host.rsplit('@').next()?;
        Some(host.to_string()).filter(|h| !h.is_empty())
    };
    let raw = title
        .map(str::to_string)
        .filter(|t| !t.trim().is_empty() && t.trim() != url)
        .or_else(host)
        .unwrap_or_else(|| "Link".into());
    let clean = clean_name(&raw);
    if clean.is_empty() { "Link".into() } else { clean }
}

/// `raw`, a name from another program, without slashes, control and unseen characters, and dots,
/// dashes and spaces at its start. Empty when nothing is left. Cut to [`LINK_NAME_MAX`] bytes so "
/// (N).desktop" fits the 255-byte file name limit.
pub fn clean_name(raw: &str) -> String {
    let mut clean = String::new();
    let seen = |c: &char| !crate::newshortcut::hidden(*c) && *c != '/';
    let led = |c: &char| c.is_whitespace() || matches!(c, '.' | '-');
    for c in raw.chars().filter(seen).skip_while(led) {
        if clean.len() + c.len_utf8() > LINK_NAME_MAX {
            break;
        }
        clean.push(c);
    }
    clean.truncate(clean.trim_end().len());
    clean
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;

    #[test]
    fn a_document_portal_path_names_a_file_in_one_document() {
        let root = document_root();
        for (rel, named) in [
            ("abc/x.png", true),
            ("abc/dir/x.png", true),
            ("", false),
            ("abc", false),
            ("abc/../../../etc/passwd", false),
            ("by-app", false),
            ("by-app/org.example.App/abc/x.png", false),
        ] {
            let path = root.join(rel);
            assert_eq!(portal_exported(&path), named.then(|| path.clone()), "{rel:?}");
            let sandbox = Path::new(SANDBOX_DOCUMENTS).join(rel);
            assert_eq!(portal_exported(&sandbox), named.then_some(path), "a sandbox's {rel:?}");
        }
        assert_eq!(portal_exported(Path::new("/home/u/x.png")), None);
    }

    const APP: &str = "org.example.App";

    /// A document root holding document `abc` with `x.png`, lent to [`APP`], and document `def`
    /// with `y.png`, lent to another app.
    fn lending_root(t: &Path) -> PathBuf {
        let root = t.join("doc");
        for (doc, name, app) in [("abc", "x.png", APP), ("def", "y.png", "org.example.Other")] {
            std::fs::create_dir_all(root.join(doc)).unwrap();
            std::fs::write(root.join(doc).join(name), "png").unwrap();
            std::fs::create_dir_all(root.join("by-app").join(app).join(doc)).unwrap();
        }
        root
    }

    #[test]
    fn a_sandboxed_list_is_taken_only_when_every_item_is_a_file_lent_to_its_app() {
        let t = tempfile::tempdir().unwrap();
        let root = lending_root(t.path());
        let doc = Dropped::File(root.join("abc/x.png"));
        let app = Some(APP);
        let listed = [doc.clone(), file("/run/flatpak/doc/abc/x.png")];
        let lent = items_lent(&root, app, &listed);
        assert_eq!(lent, Some(vec![doc.clone(), doc.clone()]), "as the session has them");
        assert_eq!(items_lent(&root, app, &[]), None, "an empty list");
        let link = Dropped::Url { url: "https://example.com".into(), title: None };
        let other = Dropped::File(root.join("def/y.png"));
        for (item, why) in [
            (file("/home/u/.ssh/id_ed25519"), "one path outside the document portal"),
            (link, "a link"),
            (other, "a document lent to another app"),
        ] {
            assert_eq!(items_lent(&root, app, &[doc.clone(), item]), None, "{why}");
        }
        let doc = std::slice::from_ref(&doc);
        assert_eq!(items_lent(&root, None, doc), None, "no app");
        assert_eq!(items_lent(&root, Some("../abc"), doc), None, "no id the portal could name");
    }

    #[test]
    fn a_document_is_lent_only_through_its_own_view_and_never_by_app() {
        let t = tempfile::tempdir().unwrap();
        let root = lending_root(t.path());
        std::os::unix::fs::symlink("/etc", root.join("abc/link")).unwrap();
        let doc = root.join("abc/x.png");
        let roots = [root.to_str().unwrap(), SANDBOX_DOCUMENTS, "/run//flatpak/./doc/"];
        for (rel, lent) in [
            ("abc/x.png", true),
            ("abc//./x%2Epng", true),
            ("abc%2Fx.png", true),
            ("", false),
            ("abc", false),
            ("def/y.png", false),
            ("abc/../def/y.png", false),
            ("abc/%2E%2E/def/y.png", false),
            ("../..", false),
            ("../../../etc/passwd", false),
            ("/etc/passwd", false),
            ("abc/link/passwd", false),
            ("abc/x.png%00", false),
            ("by-app/org.example.App/abc/x.png", false),
            ("by-app/org.example.Other/def/y.png", false),
        ] {
            for root_named in roots {
                let path = file_uri_path(&format!("file://{root_named}/{rel}")).unwrap();
                let got = lent_unlinked(&root, Some(APP), &path);
                assert_eq!(got, lent.then(|| doc.clone()), "{path:?}");
            }
        }
        for near in ["/run/flatpak/docs/abc/x.png", "/run/flatpak/abc/x.png", "abc/x.png"] {
            assert_eq!(lent_unlinked(&root, Some(APP), Path::new(near)), None, "{near}");
        }
        std::fs::create_dir_all(root.join("by-app/snap.chat/abc")).unwrap();
        assert_eq!(lent_unlinked(&root, Some("snap.chat"), &doc), Some(doc), "a snap");
    }

    #[test]
    fn the_mark_names_a_sandboxed_programs_portal_app_and_drops_a_forged_one() {
        let ms = |m: &[&str]| m.iter().map(|m| m.to_string()).collect::<Vec<_>>();
        let forged = format!("{SANDBOXED_APP}org.example.Other");
        let own = format!("{SANDBOXED_APP}{APP}");
        let mut offered = ms(&[URI_LIST, &forged, SANDBOXED]);
        mark_sandboxed(&mut offered, &Mark::Sandboxed(Some(APP.into())));
        assert_eq!(offered, ms(&[URI_LIST, SANDBOXED, &own]));
        assert_eq!(Mark::of(&offered), Mark::Sandboxed(Some(APP.into())));
        let mut offered = ms(&[URI_LIST, &forged]);
        mark_sandboxed(&mut offered, &Mark::Host);
        assert_eq!(offered, ms(&[URI_LIST]), "a host program's forged app");
        assert_eq!(Mark::of(&offered), Mark::Host);
        let mut offered = ms(&[URI_LIST]);
        mark_sandboxed(&mut offered, &Mark::Sandboxed(Some("a/../b".into())));
        assert_eq!(offered, ms(&[URI_LIST, SANDBOXED]), "an id no portal names");
        assert_eq!(Mark::of(&offered), Mark::Sandboxed(None));
        assert_eq!(Mark::of(&ms(&[&forged])), Mark::Host, "an app type without the sandbox mark");
    }

    /// A document root holding `abc/dir/` with a file, a folder link and a file link that point
    /// outside it.
    fn linked_root(t: &Path) -> PathBuf {
        use std::os::unix::fs::symlink;
        let outside = t.folder("outside");
        outside.file("key", "secret");
        let root = t.join("doc");
        let dir = root.folder("abc/dir");
        dir.file("mine.txt", "mine");
        symlink(&outside, dir.join("link")).unwrap();
        symlink(outside.join("key"), dir.join("key")).unwrap();
        root
    }

    #[test]
    fn a_document_file_is_exported_only_when_no_link_lies_on_its_path() {
        let t = tempfile::tempdir().unwrap();
        let root = linked_root(t.path());
        let dir = root.join("abc/dir");
        assert!(exported_unlinked(&root, &dir.join("mine.txt")), "a file");
        assert!(!exported_unlinked(&root, &dir.join("link/key")), "a file through a linked folder");
        assert!(!exported_unlinked(&root, &dir.join("key")), "a link itself");
        assert!(!exported_unlinked(&root, &dir.join("gone.txt")), "no file");
        assert!(
            !exported_unlinked(&root, &t.path().join("outside/key")),
            "a file outside the root"
        );
    }

    /// The document portal, whose every key stands for the file at this path.
    struct Portal(PathBuf);

    #[zbus::interface(name = "org.freedesktop.portal.FileTransfer")]
    impl Portal {
        #[zbus(property, name = "version")]
        fn version(&self) -> u32 {
            1
        }

        fn retrieve_files(
            &self,
            _key: &str,
            _options: std::collections::HashMap<String, zbus::OwnedVariant>,
        ) -> Vec<String> {
            vec![self.0.display().to_string()]
        }
    }

    /// Trades a key that a sandboxed program got for `item`, as each paste of it does.
    pub(crate) fn pasting(item: PathBuf) -> impl Fn() -> io::Result<Vec<PathBuf>> {
        use reprisebus::testbus;
        let bus = testbus::bus_with_no_services();
        let (portal, conn) = zbus::block_on(async {
            let portal = testbus::connect(&bus.1).await;
            testbus::serve(&portal, "/org/freedesktop/portal/documents", Portal(item)).await;
            portal.request_name("org.freedesktop.portal.Documents").await.unwrap();
            (portal, testbus::connect(&bus.1).await)
        });
        let transfer = FileTransfer::on(conn).unwrap();
        move || {
            let _served = (&bus, &portal);
            traded(&transfer, b"key\0")
        }
    }

    #[test]
    fn a_keys_file_is_copied_only_while_neither_it_nor_a_folder_on_its_way_is_a_link() {
        let t = tempfile::tempdir().unwrap();
        let at = |p: &str| t.path().join(p);
        for (file, holds) in [("app/d/key", "mine"), ("ssh/key", "secret")] {
            std::fs::create_dir_all(at(file).parent().unwrap()).unwrap();
            std::fs::write(at(file), holds).unwrap();
        }
        std::fs::create_dir(at("dest")).unwrap();
        let paste = pasting(at("app/d/key"));
        let copy = |files: Vec<PathBuf>| {
            let (dest, op) = (at("dest"), crate::ops::DropOp::Copy);
            crate::ops::put_in(&files[0], "key", false, &dest, op, &[], &|_| None)
        };
        assert_eq!(copy(paste().unwrap()).unwrap(), "key");
        for (offered, secret) in [("app/d", "ssh"), ("app/d/key", "ssh/key")] {
            let pasted = paste().unwrap();
            std::fs::rename(at(offered), at("was")).unwrap();
            std::os::unix::fs::symlink(at(secret), at(offered)).unwrap();
            assert!(copy(pasted).is_err(), "{offered}: a link since the paste");
            assert!(paste().is_err(), "{offered}: a link before the paste");
            std::fs::remove_file(at(offered)).unwrap();
            std::fs::rename(at("was"), at(offered)).unwrap();
        }
        let copied: Vec<_> = std::fs::read_dir(at("dest")).unwrap().flatten().collect();
        assert_eq!(copied.len(), 1);
        assert_eq!(std::fs::read_to_string(copied[0].path()).unwrap(), "mine");
    }

    #[test]
    fn a_keys_file_opens_through_a_link_above_the_home_folder_and_none_below() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home/u");
        t.file("var/home/u/d/a.txt", "a");
        std::os::unix::fs::symlink("var/home", t.path().join("home")).unwrap();
        std::os::unix::fs::symlink("d", home.join("link")).unwrap();
        let opens = |home: Option<&Path>, path: PathBuf| {
            let root = keyed_root(home.map(Path::to_path_buf), &path);
            open_unlinked_below(&root, &path, libc::O_PATH).is_ok()
        };
        assert!(opens(Some(&home), home.join("d/a.txt")));
        assert!(opens(Some(&home), home.clone()), "the home folder itself");
        assert!(!opens(Some(&home), home.join("link/a.txt")), "a link in it");
        assert!(!opens(None, home.join("d/a.txt")), "a link outside a home folder");
    }

    #[test]
    fn a_regular_file_below_the_document_root_opens_through_no_link() {
        let t = tempfile::tempdir().unwrap();
        let root = linked_root(t.path());
        let dir = root.join("abc/dir");
        DOCUMENT_ROOT.set(Some(root));
        let read = |p: PathBuf| crate::ops::read_regular(&p, 64);
        assert_eq!(read(dir.join("mine.txt")).unwrap(), b"mine");
        assert!(read(dir.join("link/key")).is_err(), "a linked folder");
        assert!(read(dir.join("key")).is_err(), "a linked file");
        assert_eq!(
            read(t.path().join("outside/key")).unwrap(),
            b"secret",
            "outside the root a file opens as before"
        );
    }

    fn file(p: &str) -> Dropped {
        Dropped::File(PathBuf::from(p))
    }

    #[test]
    fn a_drag_of_files_encodes_each_form_and_decodes_back() {
        let paths = [PathBuf::from("/d/my notes.txt"), PathBuf::from("/d/a%b")];
        let list = encode_files(&paths, URI_LIST).unwrap();
        assert_eq!(list, b"file:///d/my%20notes.txt\r\nfile:///d/a%25b\r\n");
        assert_eq!(decode(URI_LIST, &list), [file("/d/my notes.txt"), file("/d/a%b")]);
        assert_eq!(
            encode_files(&paths, GNOME_FILES).unwrap(),
            b"copy\nfile:///d/my%20notes.txt\nfile:///d/a%25b"
        );
        assert_eq!(encode_files(&paths, TEXT_UTF8).unwrap(), b"/d/my notes.txt\n/d/a%b");
        let odd = [PathBuf::from("/d/two\nlines"), PathBuf::from("/d/ok")];
        assert_eq!(encode_files(&odd, TEXT_UTF8).unwrap(), b"/d/ok");
        assert_eq!(encode_files(&odd[..1], TEXT_UTF8), None);
        assert_eq!(encode_files(&paths, MOZ_URL), None);
    }

    #[test]
    fn a_link_is_read_before_a_uri_list_and_plain_text_is_refused() {
        for (offered, picked, what) in [
            (&["text/plain", URI_LIST, MOZ_URL, HTML][..], Some(MOZ_URL), "a page's link"),
            (&[MOZ_URL, "text/x-moz-url-data", URI_LIST, HTML], Some(MOZ_URL), "a page's link"),
            (&["text/plain", MOZ_URL], Some(MOZ_URL), "a link alone"),
            (&["text/plain", URI_LIST], Some(URI_LIST), "files"),
            (&[URI_LIST, MOZ_URL, "text/plain"], Some(URI_LIST), "no markup: files from a browser"),
            (&["text/plain;charset=utf-8", "UTF8_STRING"], None, "text"),
        ] {
            assert_eq!(pick_mime(offered), picked, "{what}: {offered:?}");
        }
        assert!(is_link_mime(MOZ_URL) && !is_link_mime(URI_LIST));
    }

    #[test]
    fn a_bin_drag_is_read_as_its_own_uri_list() {
        assert_eq!(pick_mime(&[BIN_FILES, "text/plain"]), Some(BIN_FILES));
        let paths = [PathBuf::from("/h/.local/share/Trash/files/a b")];
        let bytes = encode_files(&paths, BIN_FILES).unwrap();
        assert_eq!(bytes, encode_files(&paths, URI_LIST).unwrap());
        assert_eq!(decode(BIN_FILES, &bytes), [Dropped::File(paths[0].clone())]);
        assert!(names_files(&[BIN_FILES]), "held to the sandbox rules");
    }

    #[test]
    fn a_sandboxed_programs_files_are_read_through_the_portal() {
        assert_eq!(pick_mime(&[URI_LIST, FILE_TRANSFER, "text/plain"]), Some(FILE_TRANSFER));
        assert_eq!(pick_mime(&[FILE_TRANSFER, MOZ_URL]), Some(MOZ_URL));
        assert_eq!(pick_mime(&[FILE_TRANSFER, URI_LIST, HOST_FILES]), Some(URI_LIST));
        assert!(through_portal(&[FILE_TRANSFER]));
        assert!(!through_portal(&[FILE_TRANSFER, HOST_FILES]));
        assert!(!through_portal(&[URI_LIST, HOST_FILES]));
        assert!(!is_link_mime(FILE_TRANSFER));
        assert!(decode(FILE_TRANSFER, b"1234\0").is_empty());
    }

    #[test]
    fn a_uri_list_decodes_escapes_hosts_comments_and_crlf() {
        let list = b"# from a file manager\r\nfile:///home/u/a%20b.txt\r\n\
            file://localhost/tmp/x\r\nfile://elsewhere/tmp/y\r\n\r\n\
            https://example.org/page\r\nmailto:a@b\r\n";
        assert_eq!(
            decode(URI_LIST, list),
            [
                file("/home/u/a b.txt"),
                file("/tmp/x"),
                Dropped::Url { url: "https://example.org/page".into(), title: None },
            ]
        );
        assert_eq!(
            decode(URI_LIST, b"file:///t/%FF.txt\n"),
            [Dropped::File(PathBuf::from(OsStr::from_bytes(b"/t/\xFF.txt")))]
        );
    }

    #[test]
    fn a_file_uri_takes_any_case_and_one_slash_and_names_another_computers_share() {
        let own = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
        let [own, capitals] =
            [own.clone(), own.to_uppercase()].map(|h| format!("file://{}/a%20b", h.trim()));
        for uri in [
            "file:///a%20b",
            "FILE:///a%20b",
            "file:/a%20b",
            "File://LocalHost/a%20b",
            &own,
            &capitals,
        ] {
            assert_eq!(file_uri_path(uri), Some("/a b".into()), "{uri}");
            assert_eq!(file_uri_share(uri), None, "{uri}");
        }
        for (uri, share) in [
            ("file://nas/share", Some("smb://nas/share")),
            ("FILE://nas", Some("smb://nas")),
            ("file://localhost", None),
            ("file:a", None),
            ("files:///a", None),
        ] {
            assert_eq!(file_uri_path(uri), None, "{uri}");
            assert_eq!(file_uri_share(uri).as_deref(), share, "{uri}");
        }
    }

    #[test]
    fn a_browser_link_decodes_from_utf16_with_its_title() {
        let text = "https://example.org/a\nExample Domain";
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let want = [Dropped::Url {
            url: "https://example.org/a".into(),
            title: Some("Example Domain".into()),
        }];
        assert_eq!(decode(MOZ_URL, &bytes), want);
        let bare: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(MOZ_URL, &bare), want);
        assert_eq!(decode(MOZ_URL, text.as_bytes()), want);
        assert_eq!(
            decode(MOZ_URL, b"file:///tmp/a\na\nhttp://x.test/\n\n"),
            [file("/tmp/a"), Dropped::Url { url: "http://x.test/".into(), title: None }]
        );
    }

    #[test]
    fn a_script_or_a_broken_link_is_no_drop() {
        assert!(decode(URI_LIST, b"javascript:alert(1)\n").is_empty());
        assert!(decode(URI_LIST, b"about:blank\n").is_empty());
        assert!(decode(MOZ_URL, b"https://a.test/\x07x\nT").is_empty());
    }

    #[test]
    fn a_link_is_named_after_its_title_else_its_host() {
        assert_eq!(link_name("https://example.org/a", Some("Example Domain")), "Example Domain");
        assert_eq!(
            link_name("https://user@www.example.org:8080/a?q#f", None),
            "www.example.org:8080"
        );
        assert_eq!(link_name("https://example.org", Some("  ")), "example.org");
        let wordless = "https://example.org/linked";
        assert_eq!(link_name(wordless, Some(wordless)), "example.org");
        assert_eq!(link_name("https://x.test/", Some("a/b\nc")), "abc");
        assert_eq!(link_name("https://x.test/", Some("..")), "Link");
        assert_eq!(link_name("https:///", None), "Link");
        let long = link_name("https://x.test/", Some(&"é".repeat(300)));
        assert_eq!((long.len(), long.chars().count()), (200, 100));
        let cjk = link_name("https://x.test/", Some(&"漢".repeat(100)));
        assert_eq!((cjk.len(), cjk.chars().count()), (198, 66));
        assert!(format!("{cjk} (99).desktop").len() <= 255);
    }

    #[test]
    fn the_host_of_a_link_is_the_one_a_browser_goes_to() {
        let host = |uri: &str| uri_host(uri).unwrap_or_default();
        for (uri, shown) in [
            ("https://example.org/a?b=@c.example", "example.org"),
            ("https://bank.example:pass@evil.example:8443/", "evil.example"),
            ("https://evil.example\\@bank.example/", "evil.example"),
            ("https:evil.example/x", "evil.example"),
            ("https:///evil.example", "evil.example"),
            ("ht\ntps://evil\t.example", "evil.example"),
            ("http://[::1]:80/", "[::1]"),
            ("http://[::1]/", "[::1]"),
            ("FTP://files.example/pub", "files.example"),
            ("snap://openscad?channel=edge", ""),
            ("steam://run/440", ""),
            ("vscode://file/srv/a.rs", ""),
            ("mailto:someone@example.org", ""),
        ] {
            assert_eq!(host(uri), shown, "{uri}");
        }
    }

    #[test]
    fn only_a_web_url_makes_a_link() {
        assert!(is_web_url("https://a.test/x?y#z"));
        assert!(is_web_url("FTP://a.test/"));
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "https://a.test/\nX=y", "nope"] {
            assert!(!is_web_url(bad), "{bad}");
        }
    }
}
