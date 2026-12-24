//! MIME type relations from shared-mime-info's `aliases` and `subclasses`
//! files, plus the implied rules: each `text/*` is a `text/plain`, and each
//! type but `inode/*` is an `application/octet-stream`. With them its
//! `generic-icons`, the icon of a type's sort.

use reprisexdg::under_home;
use reprisexdg::worker::{WAIT, Worker};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Debug, Default)]
pub struct MimeTree {
    aliases: HashMap<String, String>,
    parents: HashMap<String, Vec<String>>,
    generic: HashMap<String, String>,
}

impl MimeTree {
    /// The user's and the system's database folders; the user's alias and generic icon win.
    pub fn load() -> MimeTree {
        MimeTree::load_from(&crate::apps::mime_dirs())
    }

    /// [`MimeTree::load`], shared by the process and read again, at most every 5 s, when its
    /// files change.
    pub fn shared() -> Arc<MimeTree> {
        static LIVE: LazyLock<Live> =
            LazyLock::new(|| Live::new(crate::apps::mime_dirs(), RECHECK));
        LIVE.get()
    }

    pub fn load_from(dirs: &[PathBuf]) -> MimeTree {
        let read = |d: &PathBuf, f: &str| std::fs::read_to_string(d.join(f)).unwrap_or_default();
        let [aliases, subclasses, generic] =
            FILES.map(|f| dirs.iter().map(|d| read(d, f)).collect::<Vec<String>>());
        MimeTree::parse(
            aliases.iter().map(String::as_str),
            subclasses.iter().map(String::as_str),
        )
        .with_generic_icons(generic.iter().map(String::as_str))
    }

    /// Each text is lines of two types; the first text to name an alias wins.
    pub fn parse<'a>(
        aliases: impl IntoIterator<Item = &'a str>,
        subclasses: impl IntoIterator<Item = &'a str>,
    ) -> MimeTree {
        let mut t = MimeTree::default();
        for (a, b) in aliases.into_iter().flat_map(pairs) {
            t.aliases.entry(a).or_insert(b);
        }
        for (a, b) in subclasses.into_iter().flat_map(pairs) {
            let ps = t.parents.entry(a).or_default();
            if !ps.contains(&b) {
                ps.push(b);
            }
        }
        t
    }

    /// Each text is `TYPE:ICON` lines; the first text to name a type wins.
    pub fn with_generic_icons<'a>(mut self, texts: impl IntoIterator<Item = &'a str>) -> MimeTree {
        for (mime, icon) in
            (texts.into_iter().flat_map(str::lines)).filter_map(|l| l.split_once(':'))
        {
            let mime = mime.trim().to_ascii_lowercase();
            self.generic.entry(mime).or_insert(icon.trim().to_string());
        }
        self
    }

    /// The theme icon of the sort of thing `mime` is (`package-x-generic`), where the database names
    /// one. An `application/*` type without one of its own is the package or office document its
    /// nearest parent with one is. No other icon passes down: Ogg sound is a kind of Ogg video, and
    /// an SVG picture of XML text.
    pub fn generic_icon(&self, mime: &str) -> Option<&str> {
        let mime = self.canonical(mime);
        if let Some(own) = self.generic.get(&mime) {
            return Some(own);
        }
        if !mime.starts_with("application/") {
            return None;
        }
        (self.lineage(&mime).iter())
            .find_map(|m| self.generic.get(m))
            .map(String::as_str)
            .filter(|icon| *icon == PACKAGE_ICON || icon.starts_with("x-office-"))
    }

    pub fn canonical(&self, mime: &str) -> String {
        let m = mime.to_ascii_lowercase();
        self.aliases.get(&m).cloned().unwrap_or(m)
    }

    /// `mime` as given, the type its alias names, then that type's other aliases; lower-cased.
    pub fn names(&self, mime: &str) -> Vec<String> {
        let canonical = self.canonical(mime);
        let mut out = vec![mime.to_ascii_lowercase()];
        let mut aliases: Vec<&String> = self
            .aliases
            .iter()
            .filter(|(_, to)| **to == canonical)
            .map(|(alias, _)| alias)
            .collect();
        aliases.sort();
        for m in std::iter::once(&canonical).chain(aliases) {
            if !out.contains(m) {
                out.push(m.clone());
            }
        }
        out
    }

    /// Whether `mime` is `base`, a subclass of it at any depth, or, for a
    /// `major/*` base, any type under that major. Aliases count as their types.
    pub fn is_a(&self, mime: &str, base: &str) -> bool {
        let base = self.canonical(base);
        let mut seen = HashSet::new();
        let mut todo = vec![self.canonical(mime)];
        while let Some(m) = todo.pop() {
            if !seen.insert(m.clone()) {
                continue;
            }
            if m == base || implied(&m, &base) {
                return true;
            }
            if let Some(ps) = self.parents.get(&m) {
                todo.extend(ps.iter().map(|p| self.canonical(p)));
            }
        }
        false
    }

    /// `mime` and its kinds, nearest first: as named, its alias target, parents
    /// breadth-first, then `text/plain` for `text/*`. The default program is
    /// looked up along it. `application/octet-stream` is left out so a default for
    /// an unknown file doesn't open every type with no default of its own.
    pub fn lineage(&self, mime: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let push = |out: &mut Vec<String>, m: String| {
            if !out.contains(&m) && m != "application/octet-stream" {
                out.push(m);
            }
        };
        push(&mut out, mime.to_ascii_lowercase());
        push(&mut out, self.canonical(mime));
        let mut i = 0;
        while i < out.len() {
            for p in self.parents.get(&out[i]).cloned().unwrap_or_default() {
                push(&mut out, self.canonical(&p));
            }
            i += 1;
        }
        if out.iter().any(|m| m.starts_with("text/")) {
            push(&mut out, "text/plain".into());
        }
        out
    }
}

/// The generic icon of an archive or a compressed file.
pub const PACKAGE_ICON: &str = "package-x-generic";

/// How long [`MimeTree::shared`] keeps a tree before it looks for a changed database.
const RECHECK: Duration = Duration::from_secs(5);

/// Each of the [`FILES`]' mtime and length, None for a missing one.
type Stamp = Vec<Option<(SystemTime, u64)>>;

/// A tree from `dirs`, read and looked at again (`every`) on a worker: the user's folder can sit
/// on a stopped network mount, so a call waits only [`WAIT`] for the first read and never a look.
struct Live {
    dirs: Vec<PathBuf>,
    every: Duration,
    reads: Worker,
    /// The tree, the stamp it was read at, and when the files were last looked at.
    tree: Mutex<Option<(Arc<MimeTree>, Stamp, Instant)>>,
    system: OnceLock<Arc<MimeTree>>,
    /// A read or a look is out, from its ask until its job ends or is dropped.
    out: AtomicBool,
    /// Taken by the caller that asks for the first read, so a second waits for that ask.
    asking: Mutex<()>,
}

/// Clears [`Live::out`] when the job holding it ends or is dropped unrun.
struct Ends(&'static AtomicBool);

impl Drop for Ends {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Live {
    fn new(dirs: Vec<PathBuf>, every: Duration) -> Live {
        Live {
            dirs,
            every,
            reads: Worker::new("mime tree"),
            tree: Mutex::new(None),
            system: OnceLock::new(),
            out: AtomicBool::new(false),
            asking: Mutex::new(()),
        }
    }

    fn get(&'static self) -> Arc<MimeTree> {
        if let Some(tree) = self.current() {
            return tree;
        }
        let asking = lock(&self.asking);
        if !self.out.swap(true, Ordering::AcqRel) {
            let ends = Ends(&self.out);
            // Checked after the swap, which sees the tree of a read that ended just before it.
            if lock(&self.tree).is_none() {
                let read = self.reads.send(move || {
                    let _ends = ends;
                    self.read();
                });
                read.wait(WAIT);
            }
        }
        drop(asking);
        self.current().unwrap_or_else(|| {
            let system = || {
                log::warn!("mime types: home does not answer; its types are left out");
                let dirs = self.dirs.iter().filter(|d| !under_home(d)).cloned();
                Arc::new(MimeTree::load_from(&dirs.collect::<Vec<_>>()))
            };
            self.system.get_or_init(system).clone()
        })
    }

    /// The tree read so far, sending a look at the files when it is due.
    fn current(&'static self) -> Option<Arc<MimeTree>> {
        let mut held = lock(&self.tree);
        let (tree, stamp, looked) = held.as_mut()?;
        if looked.elapsed() >= self.every && !self.out.swap(true, Ordering::AcqRel) {
            *looked = Instant::now();
            let (ends, stamp) = (Ends(&self.out), stamp.clone());
            drop(self.reads.send(move || {
                let _ends = ends;
                if self.stamp() != stamp {
                    self.read();
                }
            }));
        }
        Some(tree.clone())
    }

    /// Stamped before the read: a write in between leaves an old stamp, so the next look reads
    /// again.
    fn read(&self) {
        let stamp = self.stamp();
        let tree = Arc::new(MimeTree::load_from(&self.dirs));
        *lock(&self.tree) = Some((tree, stamp, Instant::now()));
    }

    fn stamp(&self) -> Stamp {
        let files = self.dirs.iter().flat_map(|d| FILES.map(|f| d.join(f)));
        files
            .map(|p| {
                let m = std::fs::metadata(p).ok()?;
                Some((m.modified().ok()?, m.len()))
            })
            .collect()
    }
}

const FILES: [&str; 3] = ["aliases", "subclasses", "generic-icons"];

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn implied(mime: &str, base: &str) -> bool {
    let major = mime.split('/').next().unwrap_or("");
    match base {
        "text/plain" => major == "text",
        "application/octet-stream" => major != "inode",
        b => b.strip_suffix("/*") == Some(major),
    }
}

fn pairs(text: &str) -> impl Iterator<Item = (String, String)> + '_ {
    text.lines().filter_map(|l| {
        let mut w = l.split_whitespace();
        match (w.next(), w.next()) {
            (Some(a), Some(b)) if !a.starts_with('#') => {
                Some((a.to_ascii_lowercase(), b.to_ascii_lowercase()))
            }
            _ => None,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> MimeTree {
        MimeTree::parse(
            [
                "application/x-pdf application/pdf\nimage/jpg image/jpeg\n",
                "application/x-pdf application/other\n",
            ],
            ["application/x-shellscript application/x-executable\n\
                 application/x-shellscript text/plain\n\
                 image/svg+xml application/xml\n\
                 application/xml text/plain\n\
                 application/vnd.oasis.opendocument.text application/zip\n\
                 # comment line\n"],
        )
    }

    #[test]
    fn a_subclass_is_its_parents_and_their_parents() {
        let t = tree();
        assert!(t.is_a("image/svg+xml", "application/xml"));
        assert!(t.is_a("image/svg+xml", "text/plain"), "two steps up");
        assert!(t.is_a("application/x-shellscript", "application/x-executable"));
        assert!(!t.is_a("application/xml", "image/svg+xml"), "not downwards");
        assert!(!t.is_a("application/zip", "application/pdf"));
    }

    #[test]
    fn aliases_count_as_the_types_they_name() {
        let t = tree();
        assert!(t.is_a("application/pdf", "application/x-pdf"));
        assert!(t.is_a("application/x-pdf", "application/pdf"));
        assert!(t.is_a("image/jpeg", "IMAGE/JPG"));
        assert_eq!(
            t.canonical("application/x-pdf"),
            "application/pdf",
            "the first file's alias wins"
        );
    }

    #[test]
    fn text_is_plain_text_and_everything_is_a_stream() {
        let t = MimeTree::default();
        assert!(t.is_a("text/x-csrc", "text/plain"));
        assert!(!t.is_a("image/png", "text/plain"));
        assert!(t.is_a("image/png", "application/octet-stream"));
        assert!(!t.is_a("inode/directory", "application/octet-stream"));
    }

    #[test]
    fn a_wildcard_takes_the_major_type_and_its_subclasses() {
        let t = tree();
        assert!(t.is_a("image/png", "image/*"));
        assert!(!t.is_a("text/plain", "image/*"));
        assert!(t.is_a("image/svg+xml", "text/*"), "svg is xml is text");
        assert!(t.is_a("application/vnd.oasis.opendocument.text", "application/*"));
    }

    #[test]
    fn a_lineage_runs_from_the_type_to_its_furthest_parent() {
        let t = MimeTree::parse(
            ["text/x-py text/x-python\n"],
            ["text/x-python3 text/x-python\n\
              text/x-python application/x-executable\n\
              image/svg+xml application/xml\n\
              application/xml text/plain\n\
              application/x-executable application/octet-stream\n"],
        );
        assert_eq!(
            t.lineage("text/x-python3"),
            [
                "text/x-python3",
                "text/x-python",
                "application/x-executable",
                "text/plain"
            ]
        );
        assert_eq!(
            t.lineage("text/x-py"),
            [
                "text/x-py",
                "text/x-python",
                "application/x-executable",
                "text/plain"
            ],
            "an alias walks the type it names"
        );
        assert_eq!(
            t.lineage("image/svg+xml"),
            ["image/svg+xml", "application/xml", "text/plain"]
        );
        assert_eq!(t.lineage("image/png"), ["image/png"]);
        assert_eq!(
            MimeTree::parse([], ["a/x b/y\nb/y a/x\n"]).lineage("a/x"),
            ["a/x", "b/y"]
        );
    }

    #[test]
    fn a_type_s_names_are_itself_then_its_aliases() {
        let t = MimeTree::parse(
            ["application/x-pdf application/pdf\napplication/acrobat application/pdf\n"],
            [],
        );
        let all = [
            "application/pdf",
            "application/acrobat",
            "application/x-pdf",
        ];
        assert_eq!(t.names("application/pdf"), all);
        assert_eq!(
            t.names("Application/X-PDF"),
            [
                "application/x-pdf",
                "application/pdf",
                "application/acrobat"
            ]
        );
        assert_eq!(t.names("image/png"), ["image/png"]);
    }

    #[test]
    fn a_generic_icon_is_the_types_own_or_the_package_or_document_its_parent_is() {
        let t = MimeTree::parse(
            ["application/x-rar application/vnd.rar\n"],
            [
                "application/x-raw-disk-image-xz-compressed application/x-xz\n\
              application/x-zip-compressed-fb2 application/zip\n\
              application/epub+zip application/zip\n\
              application/gpx+xml application/xml\n\
              audio/ogg application/ogg\n\
              image/openraster application/zip\n",
            ],
        )
        .with_generic_icons([
            "application/zip:x-office-drawing\n",
            "application/vnd.rar:package-x-generic\n\
             application/x-xz:package-x-generic\n\
             application/zip:package-x-generic\n\
             application/epub+zip:x-office-document\n\
             application/xml:text-html\n\
             application/ogg:video-x-generic\n",
        ]);
        let package = Some("package-x-generic");
        assert_eq!(t.generic_icon("application/x-rar"), package, "an alias");
        assert_eq!(t.generic_icon("application/VND.rar"), package);
        assert_eq!(
            t.generic_icon("application/x-raw-disk-image-xz-compressed"),
            package
        );
        assert_eq!(
            t.generic_icon("application/x-zip-compressed-fb2"),
            Some("x-office-drawing"),
            "the first file's line wins"
        );
        assert_eq!(
            t.generic_icon("application/epub+zip"),
            Some("x-office-document")
        );
        for lone in ["application/gpx+xml", "audio/ogg", "image/openraster"] {
            assert_eq!(t.generic_icon(lone), None, "{lone}");
        }
    }

    #[test]
    fn a_cycle_in_the_files_ends() {
        let t = MimeTree::parse([], ["a/x b/y\nb/y a/x\n"]);
        assert!(!t.is_a("a/x", "c/z"));
    }

    #[test]
    fn the_database_folders_are_read() {
        let d = std::env::temp_dir().join(format!("reprisefs-mimetree-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("aliases"), "image/x-foo image/foo\n").unwrap();
        std::fs::write(d.join("subclasses"), "image/foo application/xml\n").unwrap();
        std::fs::write(d.join("generic-icons"), "image/foo:x-office-drawing\n").unwrap();
        let t = MimeTree::load_from(&[d.clone(), d.join("missing")]);
        assert!(t.is_a("image/x-foo", "application/xml"));
        assert_eq!(t.generic_icon("image/x-foo"), Some("x-office-drawing"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_shared_tree_takes_a_new_subclass_once_its_look_is_due() {
        let d = tempfile::tempdir().unwrap();
        let subclasses = d.path().join("subclasses");
        std::fs::write(&subclasses, "text/x-a text/plain\n").unwrap();
        let shared = |every| -> &'static Live {
            Box::leak(Box::new(Live::new(vec![d.path().to_path_buf()], every)))
        };
        let (due, later) = (shared(Duration::ZERO), shared(Duration::from_secs(3600)));
        // The pair is the tree before and after a call that may send a look, each look let finish.
        let added = |live: &'static Live| {
            let is_new = || {
                let tree = live.get();
                live.reads.send(|| ()).recv();
                tree.is_a("application/x-new", "application/zip")
            };
            (is_new(), is_new())
        };
        assert_eq!(added(due), (false, false));
        assert_eq!(added(later), (false, false));
        std::fs::write(
            &subclasses,
            "text/x-a text/plain\napplication/x-new application/zip\n",
        )
        .unwrap();
        assert_eq!(added(due), (false, true), "read again after the look");
        assert_eq!(added(later), (false, false), "no look before it is due");
    }
}
