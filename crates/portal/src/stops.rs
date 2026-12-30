//! What a Stop means for the permissions a person remembered: the app keeps them, but its next
//! start from one asks. The frontend drops a permission as a start uses it and keeps it again only
//! once that start went live, so the grant of one asked about or stopped on its way is held here
//! until then. Screen sharing and remote control ask apart, so allowing a picture again never
//! brings control back.

use reprisebus::mutex::lock;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Serializes the writes, so the last one written holds the newest set.
static WRITE: Mutex<()> = Mutex::new(());

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum Kind {
        Screen = "screen",
        Control = "control",
    }
}

impl Kind {
    /// The table of the permission store xdg-desktop-portal keeps its tokens in.
    pub(crate) fn table(self) -> &'static str {
        match self {
            Kind::Screen => "screencast",
            Kind::Control => "remote-desktop",
        }
    }

    pub(crate) fn of_table(table: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.table() == table)
    }
}

#[derive(Clone, Default)]
pub struct Stops(Arc<Mutex<Book>>);

#[derive(Default)]
struct Book {
    /// Each with the grant last asked about, as its token held it.
    asking: Asking,
    /// How many times each app was stopped since the portal started.
    counts: HashMap<String, u64>,
    /// Where `asking` outlives the portal: a kind, an app id and any grant a line, between tabs. None
    /// keeps it in memory.
    file: Option<PathBuf>,
    /// The last save failed; the next Stop or start saves again.
    unsaved: bool,
    /// `file` is there but could not be read: every remembered start asks, as any may be of an app
    /// it lists, and it is not written over. Each save reads it again first.
    unread: bool,
}

type Asking = BTreeMap<(Kind, String), Option<String>>;

/// The file's last line: without it the list was cut short.
const END: &str = "end\n";

/// What `file` lists; a missing one lists nothing. A damaged one may have listed any app with a
/// remembered permission, so it lists them all beside what still reads. Blocking.
fn read_state(file: &Path) -> std::io::Result<Asking> {
    let text = match std::fs::read(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Asking::new()),
        read => read?,
    };
    let entry = |l: &str| {
        let mut parts = l.splitn(3, '\t');
        let (word, app) = (parts.next()?, parts.next()?);
        let kind = Kind::named(word)?;
        let odd = app.contains(|c: char| c.is_control() || c == char::REPLACEMENT_CHARACTER);
        (!odd).then(|| ((kind, app.to_string()), parts.next().map(String::from)))
    };
    let text = String::from_utf8_lossy(&text);
    let listed = text.strip_suffix(END);
    let read: Vec<_> = listed.unwrap_or(&text).lines().map(entry).collect();
    let whole = listed.is_some() && read.iter().all(Option::is_some);
    let mut asking: Asking = read.into_iter().flatten().collect();
    if !whole {
        log::warn!("{}: damaged; every remembered share asks once", file.display());
        for g in crate::grants::read_list(&file.with_file_name(crate::grants::FILE))? {
            asking.entry((g.kind, g.app)).or_default();
        }
    }
    Ok(asking)
}

impl Stops {
    pub fn kept() -> Stops {
        let dir = reprisexdg::state_home().unwrap_or_default();
        Stops::kept_in(dir.join("reprise-portal/shares-stopped"))
    }

    fn kept_in(file: PathBuf) -> Stops {
        let read = read_state(&file);
        if let Err(e) = &read {
            log::warn!("{}: {e}; every remembered share asks", file.display());
        }
        Stops(Arc::new(Mutex::new(Book {
            unread: read.is_err(),
            unsaved: read.is_err(),
            asking: read.unwrap_or_default(),
            file: Some(file),
            ..Book::default()
        })))
    }

    pub fn stop(&self, app: &str) {
        let mut book = lock(&self.0);
        *book.counts.entry(app.to_string()).or_default() += 1;
        let before = book.asking.len();
        for kind in Kind::ALL {
            book.asking.entry((kind, app.to_string())).or_default();
        }
        if book.asking.len() != before || book.unsaved {
            self.save();
        }
    }

    /// Whether `app`'s next start from a remembered permission of `kind` asks.
    pub fn asks(&self, kind: Kind, app: &str) -> bool {
        let mut book = lock(&self.0);
        if book.unsaved {
            self.save();
        }
        let key = (kind, app.to_string());
        if book.unread {
            // Listed as one that asks, its grant is held as a stopped app's is.
            book.asking.entry(key).or_default();
            return true;
        }
        book.asking.contains_key(&key)
    }

    /// Hold `grant`, which a start of `app` is asked about or was stopped with, or None to let the
    /// held one go. Nothing is held for an app whose starts do not ask.
    pub fn hold(&self, kind: Kind, app: &str, grant: Option<String>) {
        let mut book = lock(&self.0);
        if let Some(held) = book.asking.get_mut(&(kind, app.to_string()))
            && *held != grant
        {
            *held = grant;
            self.save();
        }
    }

    pub fn held(&self, kind: Kind, app: &str) -> Option<String> {
        lock(&self.0).asking.get(&(kind, app.to_string()))?.clone()
    }

    /// The Stops of `app` so far, for [`Stops::begin`].
    pub fn count(&self, app: &str) -> u64 {
        lock(&self.0).counts.get(app).copied().unwrap_or(0)
    }

    /// Whether a start of `app` may go live: none of its Stops came since `count`. With
    /// `allowed`, the person allowed its remembered permission of `kind`, which asks no more.
    pub fn begin(&self, kind: Kind, app: &str, count: u64, allowed: bool) -> bool {
        let mut book = lock(&self.0);
        if book.counts.get(app).copied().unwrap_or(0) != count {
            return false;
        }
        if allowed && book.asking.remove(&(kind, app.to_string())).is_some() {
            self.save();
        }
        true
    }

    fn save(&self) {
        let book = self.0.clone();
        blocking::unblock(move || {
            let _turn = lock(&WRITE);
            let unread = {
                let b = lock(&book);
                b.file.clone().filter(|_| b.unread)
            };
            if let Some(file) = unread {
                let read = read_state(&file);
                let mut b = lock(&book);
                b.unread = read.is_err();
                match read {
                    Ok(listed) => {
                        for (key, grant) in listed {
                            let held = b.asking.entry(key).or_default();
                            *held = held.take().or(grant);
                        }
                    }
                    Err(_) => {
                        b.unsaved = true;
                        return;
                    }
                }
            }
            let (file, text) = {
                let b = lock(&book);
                let line = |((kind, app), grant): (&(Kind, String), &Option<String>)| {
                    let grant = grant.as_ref().map_or(String::new(), |g| format!("\t{g}"));
                    format!("{}\t{app}{grant}\n", kind.name())
                };
                (b.file.clone(), b.asking.iter().map(line).collect::<String>() + END)
            };
            if let Some(file) = file {
                let unsaved = !write_state(&file, &text);
                lock(&book).unsaved = unsaved;
            }
        })
        .detach();
    }
}

/// Write `text` whole to `file`, making its folder; whether it is there now. Blocking.
pub(crate) fn write_state(file: &Path, text: &str) -> bool {
    let written = reprisefs::ops::write_atomic(file, text.as_bytes());
    if let Err(e) = &written {
        log::warn!("{}: {e}", file.display());
    }
    written.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::until;

    const APP: &str = "org.example.A";

    #[test]
    fn a_stop_makes_each_kind_ask_until_it_is_allowed_again() {
        let s = Stops::default();
        assert!(!s.asks(Kind::Screen, APP));
        s.stop(APP);
        assert!(s.asks(Kind::Screen, APP) && s.asks(Kind::Control, APP));
        assert!(!s.asks(Kind::Screen, "org.example.B"));
        let now = s.count(APP);
        assert!(s.begin(Kind::Screen, APP, now, false));
        assert!(s.asks(Kind::Screen, APP), "a start that asked nothing");
        assert!(s.begin(Kind::Screen, APP, now, true));
        assert!(!s.asks(Kind::Screen, APP));
        assert!(s.asks(Kind::Control, APP), "control asks for itself");
    }

    #[test]
    fn a_stop_during_a_start_refuses_it_and_still_asks() {
        let s = Stops::default();
        let before = s.count(APP);
        s.stop("org.example.B");
        assert!(s.begin(Kind::Screen, APP, before, false), "another app's");
        s.stop(APP);
        assert!(!s.begin(Kind::Screen, APP, before, true));
        assert!(s.asks(Kind::Screen, APP));
    }

    #[test]
    fn a_damaged_list_makes_every_remembered_app_ask_until_it_is_allowed_again() {
        const B: &str = "org.example.B";
        let whole = format!("screen\t{APP}\ncontrol\t{B}\tremote-desktop:3\n{END}");
        let bad =
            |line: &[u8]| [line, b"\ncontrol\torg.example.B\tremote-desktop:3\nend\n"].concat();
        let rows = [
            ("whole", whole.clone().into_bytes(), false, true),
            ("empty", Vec::new(), true, false),
            ("zeros", vec![0; whole.len()], true, false),
            ("cut after a line", format!("screen\t{B}\n").into_bytes(), true, false),
            ("cut in a line", whole.as_bytes()[..20].to_vec(), true, false),
            ("a line without an app", bad(b"nonsense"), true, true),
            ("an app of zeros", bad(b"screen\torg.\0\0\0"), true, true),
            ("an app of other bytes", bad(b"screen\torg.\xff\xfe"), true, true),
        ];
        for (name, text, damaged, held) in rows {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("shares-stopped");
            let remembered = format!("screen\t{APP}\tid1\ncontrol\t{APP}\tid2\n");
            std::fs::write(dir.path().join(crate::grants::FILE), remembered).unwrap();
            std::fs::write(&file, &text).unwrap();
            let s = Stops::kept_in(file.clone());
            assert!(s.asks(Kind::Screen, APP), "{name}");
            assert_eq!(s.asks(Kind::Control, APP), damaged, "{name}");
            assert_eq!(s.held(Kind::Control, B).is_some(), held, "{name}");
            assert!(!s.asks(Kind::Screen, "org.example.C"), "{name}: never remembered");
            assert!(s.begin(Kind::Screen, APP, s.count(APP), true));
            until("saved", || Arc::strong_count(&s.0) == 1);
            let again = Stops::kept_in(file);
            assert!(!again.asks(Kind::Screen, APP), "{name}: allowed again");
            assert_eq!(again.asks(Kind::Control, APP), damaged, "{name}");
        }
    }

    #[test]
    fn an_unreadable_list_makes_every_app_ask_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shares-stopped");
        std::os::unix::fs::symlink(&file, &file).unwrap();
        let s = Stops::kept_in(file.clone());
        assert!(s.asks(Kind::Screen, APP) && s.asks(Kind::Control, APP));
        let grant = Some("output:DP-1".to_string());
        s.hold(Kind::Screen, APP, grant.clone());
        assert_eq!(s.held(Kind::Screen, APP), grant);
        assert!(s.begin(Kind::Screen, APP, s.count(APP), true));
        assert!(s.asks(Kind::Screen, APP), "allowed once, it asks again");

        let mended = dir.path().join("mended");
        let listed = "screen\torg.example.A\toutput:DP-2\nscreen\torg.example.B\n\
                      control\torg.example.A\tremote-desktop:3\nend\n";
        std::fs::write(&mended, listed).unwrap();
        std::fs::rename(&mended, &file).unwrap();
        s.stop(APP);
        until("read", || !lock(&s.0).unread && !lock(&s.0).unsaved);
        assert!(s.asks(Kind::Screen, "org.example.B"), "listed before");
        assert!(s.asks(Kind::Control, APP), "stopped since");
        let held = s.held(Kind::Control, APP);
        assert_eq!(held.as_deref(), Some("remote-desktop:3"), "the list's grant");
        assert!(!s.asks(Kind::Screen, "org.example.C"));
    }

    #[test]
    fn a_failed_save_is_tried_again_at_the_next_start_or_stop() {
        type Next = fn(&Stops);
        let nexts: [(&str, Next); 2] =
            [("a start", |s| assert!(s.asks(Kind::Screen, APP))), ("a Stop", |s| s.stop(APP))];
        for (name, next) in nexts {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("state");
            std::fs::write(&folder, "in the way").unwrap();
            let s = Stops::kept_in(folder.join("shares-stopped"));
            s.stop(APP);
            until("failed", || lock(&s.0).unsaved);
            std::fs::remove_file(&folder).unwrap();
            next(&s);
            until(name, || !lock(&s.0).unsaved);
            let again = Stops::kept_in(folder.join("shares-stopped"));
            assert!(again.asks(Kind::Screen, APP), "{name}");
        }
    }

    #[test]
    fn a_stop_is_kept_over_a_restart_also_for_a_program_without_an_app_id() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("deep/shares-stopped");
        // A save under way holds the book; a late one would write over what the next `Stops` saves.
        let kept = |s: &Stops, want: &str| {
            until("saved", || Arc::strong_count(&s.0) == 1);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{want}{END}"));
        };
        let s = Stops::kept_in(file.clone());
        s.stop(APP);
        s.stop("");
        kept(&s, "screen\t\nscreen\torg.example.A\ncontrol\t\ncontrol\torg.example.A\n");
        let s = Stops::kept_in(file.clone());
        assert!(s.asks(Kind::Screen, APP) && s.asks(Kind::Control, ""));
        assert!(s.begin(Kind::Screen, APP, s.count(APP), true));
        s.hold(Kind::Control, APP, Some("remote-desktop:3".into()));
        s.hold(Kind::Screen, APP, Some("output:DP-1".into()));
        kept(&s, "screen\t\ncontrol\t\ncontrol\torg.example.A\tremote-desktop:3\n");
        let s = Stops::kept_in(file.clone());
        assert!(!s.asks(Kind::Screen, APP), "a grant is held only while it asks");
        s.stop(APP);
        let held = s.held(Kind::Control, APP);
        assert_eq!(held.as_deref(), Some("remote-desktop:3"), "past another Stop");
        kept(
            &s,
            "screen\t\nscreen\torg.example.A\ncontrol\t\ncontrol\torg.example.A\tremote-desktop:3\n",
        );
    }
}
