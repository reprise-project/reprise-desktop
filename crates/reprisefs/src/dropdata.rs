//! What a drag from another program carries: the mime type to ask for, the files and web links
//! decoded from its bytes, and the `Type=Link` file a dropped link becomes. Plain text is refused.
//! A document portal key ([`FILE_TRANSFER`]) is read and traded by `reprisebus::filetransfer`, so [`decode`] has no files for it.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// A browser's link: `url\ntitle` pairs, in UTF-16 from Firefox and
/// Chromium.
pub const MOZ_URL: &str = "text/x-moz-url";
/// One URI per line (`\r\n`-terminated), `#` lines are comments.
pub const URI_LIST: &str = "text/uri-list";
pub const FILE_TRANSFER: &str = "application/vnd.portal.filetransfer";
/// Offered, never sent, by a drag whose URI list names the files
/// themselves: Reprise's own drags, and every drag the compositor sees a
/// program outside a sandbox start (it takes the mime off a sandboxed
/// program's drag).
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
pub const FILE_TYPES: [&str; 7] = [
    URI_LIST,
    BIN_FILES,
    GNOME_FILES,
    MOZ_URL,
    FILE_TRANSFER,
    STAGED,
    crate::fileclip::KDE_CUT,
];

/// Whether `mime` is one of the [`FILE_TYPES`].
pub fn is_file_type(mime: &str) -> bool {
    FILE_TYPES.contains(&mime)
}

/// Whether an offer of `offered` carries files, links or the cut marker ([`FILE_TYPES`]).
pub fn names_files<S: AsRef<str>>(offered: &[S]) -> bool {
    offered.iter().any(|m| is_file_type(m.as_ref()))
}

/// The schemes a dropped link may have: the rest (`javascript:`,
/// `about:`, a program's own scheme) makes no link file.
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
    /// The picture beside a web page's link, whole, under a clean file name
    /// ([`crate::dragpicture`]).
    Picture {
        name: String,
        bytes: std::sync::Arc<[u8]>,
    },
}

/// Whether a drag offering `offered` has its files read through the
/// portal key: it offers one, and is not marked [`HOST_FILES`]. A
/// sandboxed program's URI list names paths inside its sandbox.
pub fn through_portal<S: AsRef<str>>(offered: &[S]) -> bool {
    let has = |mime| offered.iter().any(|m| m.as_ref() == mime);
    has(FILE_TRANSFER) && !has(HOST_FILES)
}

pub const HTML: &str = "text/html";

/// Whether a drag or selection offering `offered` comes from a sandboxed program ([`SANDBOXED`]).
pub fn sandboxed<S: AsRef<str>>(offered: &[S]) -> bool {
    offered.iter().any(|m| m.as_ref() == SANDBOXED)
}

/// Whether a web browser, or a program built on one, made a drag offering `offered`, by the types
/// it offers beside the files. It still lists a download dragged out of it, so a target copies
/// the files unless the person asks for a move. [`MOZ_URL`] says nothing: Qt offers it too.
pub fn from_browser<S: AsRef<str>>(offered: &[S]) -> bool {
    let own = ["application/x-moz-", "chromium/"];
    let browsers = |m: &S| own.iter().any(|o| m.as_ref().starts_with(o));
    offered.iter().any(browsers)
}

/// Whether a drag offering `offered` writes its files after it starts ([`STAGED`]).
pub fn staged<S: AsRef<str>>(offered: &[S]) -> bool {
    offered.iter().any(|m| m.as_ref() == STAGED)
}

/// Who made a drag or selection, as the compositor marks its types.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    Host,
    /// A sandboxed program ([`SANDBOXED`]), with the app id the document portal lends it
    /// documents under ([`SANDBOXED_APP`]) when known.
    Sandboxed(Option<String>),
}

impl Mark {
    /// The mark on a drag or selection offering `offered`.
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

    /// The document portal app id of a sandboxed program's mark.
    pub fn app(&self) -> Option<&str> {
        match self {
            Mark::Sandboxed(app) => app.as_deref(),
            Mark::Host => None,
        }
    }

    /// The types it adds to what a drag or selection offers; an app id the document portal could
    /// not name is left out.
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

/// Whether `mime` is one of the compositor's marks ([`SANDBOXED`], [`SANDBOXED_APP`]).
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
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            // SAFETY: getuid cannot fail.
            format!("/run/user/{}", unsafe { libc::getuid() }).into()
        });
    runtime.join("doc")
}

#[cfg(test)]
thread_local! {
    /// Tests: the [`document_root`] on this thread.
    pub(crate) static DOCUMENT_ROOT: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Whether `path` names a file or folder inside one document under [`document_root`]
/// (`<id>/<name>` or below), outside the per-program `by-app` views: a sandboxed program can
/// name a host file only there. A copy reads it beneath the root, following no link and refusing
/// one it would copy ([`crate::ops::links::read`]).
pub fn portal_exported(path: &Path) -> bool {
    exported_below(&document_root(), path)
}

/// [`portal_exported`] with the document portal's root at `root`, by the path's text alone.
fn exported_below(root: &Path, path: &Path) -> bool {
    use std::path::Component;
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    rel.components().count() >= 2
        && rel.components().all(|c| matches!(c, Component::Normal(_)))
        && rel.components().next() != Some(Component::Normal(OsStr::new("by-app")))
}

/// Whether `path` is [`portal_exported`] below `root` (the [`document_root`]) and opens beneath it
/// with no link on the way ([`open_unlinked_below`]). The open can wait on the portal's mount.
fn exported_unlinked(root: &Path, path: &Path) -> bool {
    exported_below(root, path) && open_unlinked_below(root, path, libc::O_PATH).is_ok()
}

/// Whether `path` is [`exported_unlinked`] below `root` in a document the portal lends `app`: its
/// `by-app/<app>/<document>` view is there. A None `app` is lent nothing. The opens can wait on
/// the portal's mount.
pub fn lent_unlinked(root: &Path, app: Option<&str>, path: &Path) -> bool {
    let Some(app) = app.filter(|a| portal_app_valid(a)) else {
        return false;
    };
    let Some(doc) = (path.strip_prefix(root).ok()).and_then(|r| r.components().next()) else {
        return false;
    };
    let view = root.join("by-app").join(app).join(doc);
    exported_unlinked(root, path) && open_unlinked_below(root, &view, libc::O_PATH).is_ok()
}

/// Opens `path` with `flags`. Below `root` (the [`document_root`]) it opens beneath that root and
/// follows no link on the way, the last step included: a sandboxed program lays out what is
/// there. Anywhere else it is a plain open.
pub fn open_unlinked_below(
    root: &Path,
    path: &Path,
    flags: libc::c_int,
) -> std::io::Result<std::os::fd::OwnedFd> {
    use crate::ops::at::{c_path, cwd, open_at, open_resolved};
    use std::os::fd::AsFd;
    let Ok(rel) = path.strip_prefix(root) else {
        return open_at(cwd(), &c_path(path)?, flags);
    };
    let held = open_at(cwd(), &c_path(root)?, libc::O_PATH | libc::O_DIRECTORY)?;
    let resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS;
    open_resolved(held.as_fd(), &c_path(rel)?, flags, resolve)
}

/// Whether the `items` a sandboxed program's link names are taken: it names no file, as the
/// document portal lends none by a link.
pub fn web_only(items: &[Dropped]) -> bool {
    !(items.iter()).any(|d| matches!(d, Dropped::File(_)))
}

/// What putting the `links` and pictures of a drop into a folder does, for its failure's words: a
/// picture is copied there, a link becomes a shortcut.
pub fn made_by(links: &[Dropped]) -> crate::ops::DropOp {
    match links.iter().any(|d| matches!(d, Dropped::Picture { .. })) {
        true => crate::ops::DropOp::Copy,
        false => crate::ops::DropOp::Shortcut,
    }
}

/// Whether the `items` of a sandboxed program the document portal knows as `app` are taken: files
/// only, each [`lent_unlinked`] to it below `root`.
pub fn all_lent(root: &Path, app: Option<&str>, items: &[Dropped]) -> bool {
    !items.is_empty()
        && (items.iter()).all(|d| matches!(d, Dropped::File(p) if lent_unlinked(root, app, p)))
}

/// The mime type to read a drag offering `offered` as, best first: a
/// browser's link (it names the page), then files through the portal
/// ([`through_portal`]), then a URI list. None when the drag carries none,
/// which refuses it.
///
/// it goes by the types alone. Qt on X11 offers [`MOZ_URL`] beside every
/// URI list, a file manager's file drag included, so [`MOZ_URL`] makes a
/// link only when the drag offers no URI list or also carries [`HTML`],
/// as every browser's link drag does.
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
                let title = pair
                    .get(1)
                    .map(|t| t.trim())
                    .filter(|t| !t.is_empty())
                    .map(str::to_string);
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

/// The bytes a drag of `paths` sends as `mime`, None for a mime it does not
/// offer ([`FILE_MIMES`]). The `copy`/`cut` form says `copy`: a target that moves
/// the files does the move itself. The text form leaves out a path that is
/// not UTF-8 or holds a line break, which one path per line cannot carry,
/// and is not offered when no path is left.
pub fn encode_files(paths: &[PathBuf], mime: &str) -> Option<Vec<u8>> {
    let uris = || {
        paths
            .iter()
            .map(|p| format!("file://{}", crate::trash::percent_encode(p)))
    };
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
            let text: Vec<&str> = paths
                .iter()
                .filter_map(|p| p.to_str())
                .filter(|p| !p.contains('\n'))
                .collect();
            (!text.is_empty()).then(|| text.join("\n").into_bytes())
        }
        _ => None,
    }
}

/// The path a `file:///p`, `file://localhost/p` or `file:/p` URI names; None for another scheme or
/// host.
pub fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let (host, path) = file_uri_parts(uri)?;
    if other_host(host) || path.is_empty() {
        return None;
    }
    let bytes = crate::trash::percent_decode(path);
    Some(PathBuf::from(OsStr::from_bytes(&bytes)))
}

/// The SMB address of what a `file://host/share` URI of another computer names; None for any other.
pub fn file_uri_share(uri: &str) -> Option<String> {
    let (host, path) = file_uri_parts(uri)?;
    other_host(host).then(|| format!("smb://{host}{path}"))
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

fn other_host(host: &str) -> bool {
    !host.is_empty() && !host.eq_ignore_ascii_case("localhost")
}

fn entry(uri: &str, title: Option<String>) -> Option<Dropped> {
    if let Some(path) = file_uri_path(uri) {
        return Some(Dropped::File(path));
    }
    if !is_web_url(uri) {
        return None;
    }
    Some(Dropped::Url {
        url: uri.to_string(),
        title,
    })
}

/// `bytes` as text: UTF-16LE when it starts with its byte order mark or
/// every second byte of the first pair is zero (ASCII in UTF-16), else
/// UTF-8. A trailing NUL goes.
fn utf16_or_utf8(bytes: &[u8]) -> String {
    let bom = bytes.starts_with(&[0xFF, 0xFE]);
    let text = if bom || (bytes.len() >= 2 && bytes[1] == 0 && bytes[0] != 0) {
        let body = if bom { &bytes[2..] } else { bytes };
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.trim_end_matches('\0').to_string()
}

/// The name of the link file for `url`: its page's `title`, else its host ([`clean_name`]).
pub fn link_name(url: &str, title: Option<&str>) -> String {
    let host = || {
        let rest = url.split_once("://")?.1;
        let host = rest.split(['/', '?', '#']).next()?;
        let host = host.rsplit('@').next()?;
        Some(host.to_string()).filter(|h| !h.is_empty())
    };
    let raw = title
        .map(str::to_string)
        .filter(|t| !t.trim().is_empty())
        .or_else(host)
        .unwrap_or_else(|| "Link".into());
    let clean = clean_name(&raw);
    if clean.is_empty() {
        "Link".into()
    } else {
        clean
    }
}

/// `raw`, a name from another program, as part of one file name: without slashes, control and
/// unseen characters, and dots, dashes and spaces it starts with. Empty when nothing is left. Cut
/// to [`LINK_NAME_MAX`] bytes on a character boundary so " (N).desktop" fits the 255-byte file
/// name limit.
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
mod tests {
    use super::*;

    #[test]
    fn a_document_portal_path_climbing_out_of_it_is_not_exported() {
        let root = document_root();
        assert!(portal_exported(&root.join("abc/x.png")));
        assert!(!portal_exported(&root.join("abc/../../../etc/passwd")));
        assert!(!portal_exported(Path::new("/home/u/x.png")));
    }

    #[test]
    fn a_document_portal_path_names_a_file_in_one_document() {
        let root = document_root();
        assert!(
            portal_exported(&root.join("abc/dir/x.png")),
            "a file in a folder"
        );
        assert!(!portal_exported(&root), "the root");
        assert!(!portal_exported(&root.join("abc")), "a document itself");
        assert!(!portal_exported(
            &root.join("by-app/org.example.App/abc/x.png")
        ));
        assert!(!portal_exported(&root.join("by-app")));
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
        assert!(all_lent(&root, app, std::slice::from_ref(&doc)));
        assert!(!all_lent(&root, app, &[]), "an empty list");
        assert!(
            !all_lent(&root, app, &[doc.clone(), file("/home/u/.ssh/id_ed25519")]),
            "one path outside the document portal"
        );
        let link = Dropped::Url {
            url: "https://example.com".into(),
            title: None,
        };
        assert!(!all_lent(&root, app, &[doc.clone(), link]), "a link");
        let other = Dropped::File(root.join("def/y.png"));
        assert!(
            !all_lent(&root, app, &[doc.clone(), other]),
            "a document lent to another app"
        );
        assert!(!all_lent(&root, None, std::slice::from_ref(&doc)), "no app");
        assert!(
            !all_lent(&root, Some("../abc"), &[doc]),
            "an app id the portal could not name"
        );
    }

    #[test]
    fn a_document_is_lent_only_through_its_own_view_and_never_by_app() {
        let t = tempfile::tempdir().unwrap();
        let root = lending_root(t.path());
        let app = Some(APP);
        assert!(lent_unlinked(&root, app, &root.join("abc/x.png")));
        assert!(
            !lent_unlinked(&root, app, &root.join("abc")),
            "a document itself"
        );
        assert!(
            !lent_unlinked(&root, app, &root.join("by-app").join(APP).join("abc/x.png")),
            "a path through by-app"
        );
        let snap = root.join("by-app/snap.chat/abc");
        std::fs::create_dir_all(snap).unwrap();
        assert!(
            lent_unlinked(&root, Some("snap.chat"), &root.join("abc/x.png")),
            "a snap"
        );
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
        assert_eq!(
            Mark::of(&ms(&[&forged])),
            Mark::Host,
            "an app type without the sandbox mark"
        );
    }

    /// A document root holding `abc/dir/` with a file, a folder link and a file link that point
    /// outside it.
    fn linked_root(t: &Path) -> PathBuf {
        use std::os::unix::fs::symlink;
        let outside = t.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("key"), "secret").unwrap();
        let root = t.join("doc");
        let dir = root.join("abc/dir");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mine.txt"), "mine").unwrap();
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
        assert!(
            !exported_unlinked(&root, &dir.join("link/key")),
            "a file through a linked folder"
        );
        assert!(!exported_unlinked(&root, &dir.join("key")), "a link itself");
        assert!(!exported_unlinked(&root, &dir.join("gone.txt")), "no file");
        assert!(
            !exported_unlinked(&root, &t.path().join("outside/key")),
            "a file outside the root"
        );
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
        assert_eq!(
            decode(URI_LIST, &list),
            [file("/d/my notes.txt"), file("/d/a%b")]
        );
        assert_eq!(
            encode_files(&paths, GNOME_FILES).unwrap(),
            b"copy\nfile:///d/my%20notes.txt\nfile:///d/a%25b"
        );
        assert_eq!(
            encode_files(&paths, TEXT_UTF8).unwrap(),
            b"/d/my notes.txt\n/d/a%b"
        );
        let odd = [PathBuf::from("/d/two\nlines"), PathBuf::from("/d/ok")];
        assert_eq!(encode_files(&odd, TEXT_UTF8).unwrap(), b"/d/ok");
        assert_eq!(encode_files(&odd[..1], TEXT_UTF8), None);
        assert_eq!(encode_files(&paths, MOZ_URL), None);
    }

    #[test]
    fn a_link_is_read_before_a_uri_list_and_plain_text_is_refused() {
        assert_eq!(
            pick_mime(&["text/plain", URI_LIST, MOZ_URL, HTML]),
            Some(MOZ_URL)
        );
        assert_eq!(pick_mime(&["text/plain", MOZ_URL]), Some(MOZ_URL));
        assert_eq!(pick_mime(&["text/plain", URI_LIST]), Some(URI_LIST));
        assert_eq!(
            pick_mime(&["text/plain;charset=utf-8", "UTF8_STRING"]),
            None
        );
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
    fn a_uri_list_with_a_moz_url_but_no_markup_is_a_file_drag() {
        assert_eq!(
            pick_mime(&[URI_LIST, MOZ_URL, "text/plain"]),
            Some(URI_LIST)
        );
        assert_eq!(
            pick_mime(&[MOZ_URL, "text/x-moz-url-data", URI_LIST, HTML, "text/plain"]),
            Some(MOZ_URL)
        );
    }

    #[test]
    fn a_sandboxed_programs_files_are_read_through_the_portal() {
        assert_eq!(
            pick_mime(&[URI_LIST, FILE_TRANSFER, "text/plain"]),
            Some(FILE_TRANSFER)
        );
        assert_eq!(pick_mime(&[FILE_TRANSFER, MOZ_URL]), Some(MOZ_URL));
        assert_eq!(
            pick_mime(&[FILE_TRANSFER, URI_LIST, HOST_FILES]),
            Some(URI_LIST)
        );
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
                Dropped::Url {
                    url: "https://example.org/page".into(),
                    title: None
                },
            ]
        );
        assert_eq!(
            decode(URI_LIST, b"file:///t/%FF.txt\n"),
            [Dropped::File(PathBuf::from(OsStr::from_bytes(
                b"/t/\xFF.txt"
            )))]
        );
    }

    #[test]
    fn a_file_uri_takes_any_case_and_one_slash_and_names_another_computers_share() {
        for uri in [
            "file:///a%20b",
            "FILE:///a%20b",
            "file:/a%20b",
            "File://LocalHost/a%20b",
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
            [
                file("/tmp/a"),
                Dropped::Url {
                    url: "http://x.test/".into(),
                    title: None
                }
            ]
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
        assert_eq!(
            link_name("https://example.org/a", Some("Example Domain")),
            "Example Domain"
        );
        assert_eq!(
            link_name("https://user@www.example.org:8080/a?q#f", None),
            "www.example.org:8080"
        );
        assert_eq!(link_name("https://example.org", Some("  ")), "example.org");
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
    fn only_a_web_url_makes_a_link() {
        assert!(is_web_url("https://a.test/x?y#z"));
        assert!(is_web_url("FTP://a.test/"));
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://a.test/\nX=y",
            "nope",
        ] {
            assert!(!is_web_url(bad), "{bad}");
        }
    }
}
