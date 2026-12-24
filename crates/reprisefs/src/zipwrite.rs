//! Writing into a zip browsed as a compressed folder: files saved, dropped or pasted into it,
//! entries deleted or renamed ([`edits`]), its password added, changed or removed. One or two
//! bsdtar children rewrite it whole: the first reads the zip, opened once and never through a
//! link, less what is replaced (and is left out when nothing stays); the last adds the new files
//! by name and writes a zip into a temp file beside the old one. A password job is one child.
//! The temp file must hold exactly the old entries kept plus the files added, and takes the zip's
//! place only while the zip is still the file that was read. A rewrite holds the zip locked for
//! its whole run, so rewrites of one zip take turns. A failure, Cancel or the deadline removes the
//! temp file; a crash leaves it hidden beside the zip, for a later rewrite to clear.
//! docs/security.md "Writing into zips" has the rules.

use crate::archive::{self, Entry, Key, Kind, Scratch, Store, io};
use crate::compress::{Surveyed, tell_left};
use crate::extract::{
    self, ArchiveEvent, ArchiveJob, Failure, ForUndo, MAX_ENTRIES, STDERR_TAIL, Written,
};
use crate::flock::Locked;
use crate::ops::LeftOut;
use crate::progress::{Meter, Phase, Totals};
use crate::undo::{Rewrote, ZipFile};
use reprisekit::tr;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::Permissions;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

mod edits;
pub use edits::{KEPT_MOST, Kept, NoUndo, delete_undo};
pub(crate) use edits::{is_copy_name, never_back, set_out};

/// A zip holding nothing: its end-of-central-directory record alone.
pub const EMPTY_ZIP: [u8; 22] = [
    b'P', b'K', 5, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// The most bytes a save into a zip ([`ArchiveJob::update_entry`]) rewrites, counted once on the
/// zip itself and once on the files it holds.
pub const UPDATE_MOST: u64 = 256 << 20;

/// Seconds of running time that replace every rewrite's deadline, to try a timeout by hand.
const DEADLINE_ENV: &str = "REPRISE_ZIP_DEADLINE_SECS";

/// What a rewrite's temp file ends in, apart from a document save's `.tmp`, which only its
/// sweep removes.
const TEMP_SUFFIX: &str = "zipwrite";

/// How often a rewrite waiting for another rewrite of its zip tries the zip's lock.
const HELD_EVERY: Duration = Duration::from_millis(50);

/// How often a rewrite's deadline counts the time it ran.
const WATCH_EVERY: Duration = Duration::from_millis(250);

/// Zip bytes per added file or entry kept, past its data: its local and central headers (the
/// name counted apart), data descriptor and zip64 fields, with room to spare.
const ENTRY_OVERHEAD: u64 = 512;

/// Whether `path` starts as a zip does: a local file header, or the end record of an empty one.
pub fn is_zip(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    let read = std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head));
    read.is_ok() && zip_head(&head)
}

/// Whether a rewrite may write the zip whose metadata is `meta`: a file of the user's with its
/// write bit, as the rewrite's own open checks.
pub fn takes_writes(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid has no preconditions.
    meta.is_file() && meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o200 != 0
}

fn zip_head(head: &[u8; 4]) -> bool {
    matches!(head, [b'P', b'K', 3, 4] | [b'P', b'K', 5, 6])
}

/// Files of the folder `dir` added into the zip's folder `under` (its top when empty) under
/// their paths below `dir` (`names`, plain names only). A folder replaces only the folder's own
/// entry, so it merges. A file over a folder, a folder over a file, two of one path, or a file,
/// link or device of the zip on the way to `under`, is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adding {
    pub dir: PathBuf,
    pub names: Vec<PathBuf>,
    pub under: PathBuf,
    pub over: Over,
}

/// What an [`Adding`] does where the zip holds a file of the path of one of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// The zip's file goes for good.
    Replaces,
    /// The zip's file stays, and the other is left out.
    Keeps,
    /// The names are new ones: any entry of the zip at one refuses the rewrite.
    Fresh,
}

/// What New makes in a folder of a zip ([`ArchiveJob::make_in_zip`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    Folder,
    TextDocument,
    Zip,
}

/// Why a [`rewrite`] left the zip as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unwritten {
    Cancelled,
    /// Its deadline passed.
    TooLong,
    Failed(String),
    /// A Delete Undo was to take back that could not keep its copy, so it deleted nothing.
    Unkept(NoUndo),
}

impl Unwritten {
    /// The reason an error box gives.
    pub fn why(&self) -> String {
        match self {
            Unwritten::Cancelled => Failure::Cancelled.why(),
            Unwritten::TooLong => tr!("archive-update-too-long"),
            Unwritten::Failed(why) => why.clone(),
            Unwritten::Unkept(no) => no.why(),
        }
    }
}

/// What a rewrite writes besides the entries it keeps.
#[derive(Clone, Copy)]
enum Writes<'a> {
    /// The files picked, each with its own mode, or with `keep_modes` the mode of the zip's file
    /// it replaces. With `shown`, the listing the person was asked about, only while each file it
    /// replaces is as listed there.
    /// With `asks`, an item that cannot be read asks first.
    Adds {
        keep_modes: bool,
        shown: Option<&'a [Entry]>,
        asks: Option<Asks<'a>>,
    },
    /// Nothing added: every file written again with the password's keys.
    Key(&'a Password),
    /// Nothing added: what a write added left out again ([`take_out`]).
    Out(&'a Entries),
    /// Nothing added: the entries at or below `roots` left out, with `keep` copied first into a
    /// file there for Undo, and left alone unless that copy holds exactly them.
    Delete {
        roots: &'a [PathBuf],
        keep: Option<&'a Path>,
    },
    /// Nothing added but a Delete's copy, its entries put back ([`put_back`]).
    Back(&'a Kept),
    /// Nothing added: the entry `from` and everything below it moved to `to`; with `now`, only
    /// while the entries at `from` are what it fingerprints.
    Rename {
        from: &'a Path,
        to: &'a Path,
        now: Option<&'a Entries>,
    },
}

/// How a job asks about an item it cannot read ([`Surveyed::look`]), and what that left out.
#[derive(Clone, Copy)]
struct Asks<'a> {
    send: &'a dyn Fn(ArchiveEvent) -> bool,
    left: &'a std::cell::RefCell<LeftOut>,
}

/// What a password job does to a zip's password, before any is typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rekey {
    Add,
    Remove,
    Change,
}

impl Rekey {
    /// Its name on Explorer's command line (`--zip-password`), and the `$doing` selector of its
    /// messages.
    pub fn arg(self) -> &'static str {
        self.word()
    }

    /// The Rekey [`Rekey::arg`] names.
    pub fn from_arg(arg: &str) -> Option<Rekey> {
        [Rekey::Add, Rekey::Remove, Rekey::Change]
            .into_iter()
            .find(|r| r.word() == arg)
    }

    fn word(self) -> &'static str {
        match self {
            Rekey::Add => "add",
            Rekey::Remove => "remove",
            Rekey::Change => "change",
        }
    }
}

/// The keys a password job reads and writes a zip with.
#[derive(Clone, Debug)]
pub enum Password {
    Add(Key),
    /// The zip's password, taken off.
    Remove(Key),
    Change {
        old: Key,
        new: Key,
    },
}

impl Password {
    pub fn rekey(&self) -> Rekey {
        match self {
            Password::Add(_) => Rekey::Add,
            Password::Remove(_) => Rekey::Remove,
            Password::Change { .. } => Rekey::Change,
        }
    }

    /// The key the zip is read with.
    fn old_key(&self) -> Option<&Key> {
        match self {
            Password::Add(_) => None,
            Password::Remove(old) | Password::Change { old, .. } => Some(old),
        }
    }

    /// The key the zip is written with.
    fn new_key(&self) -> Option<&Key> {
        match self {
            Password::Add(new) | Password::Change { new, .. } => Some(new),
            Password::Remove(_) => None,
        }
    }
}

/// The `--options` bsdtar writes an encrypted zip with: AES-256, which every crypto library
/// libarchive builds with offers.
const ENCRYPTION: &str = "zip:encryption=aes256";

/// What one [`rewrite`] may take: `most` bytes of zip and of files, and `deadline` of running
/// time (a pause stops its clock), else twice the CPU time its bsdtar children may take.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bound {
    pub most: Option<u64>,
    pub deadline: Option<Duration>,
}

impl ArchiveJob {
    /// Adds `adds` to the zip `zip` on a thread ([`rewrite`]): one [`ArchiveEvent::Landed`] with
    /// the zip and its undo ([`for_undo`]), or one [`ArchiveEvent::Failed`], a passed deadline
    /// among them. A cancelled job sends neither and leaves the zip as it was. A file that came
    /// into the zip or changed there since `shown`, the listing the replace prompt read, is not
    /// replaced: the job fails. An item that cannot be read asks first, and one a zip cannot hold is
    /// left out, as [`ArchiveJob::compress`] says; when that leaves nothing, the zip stays as it was.
    pub fn add_to_zip(
        zip: PathBuf,
        adds: Vec<Adding>,
        shown: Arc<Vec<Entry>>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let body = move |zip: &Path, m: &Arc<Meter>, send: &dyn Fn(ArchiveEvent) -> bool| {
            m.ask_on_failure();
            let left = std::cell::RefCell::default();
            let writes = Writes::Adds {
                keep_modes: false,
                shown: Some(&shown),
                asks: Some(Asks { send, left: &left }),
            };
            let mut pick = |_: &[Entry], _: &HashSet<PathBuf>| Ok(adds.to_vec());
            let wrote = rewrite_keeping(zip, &mut pick, m, Bound::default(), writes)?;
            let wrote_zip = wrote.1.read != wrote.1.left;
            match tell_left(left.into_inner(), wrote_zip, send) && wrote_zip {
                true => Ok((for_undo(zip, wrote, false), None)),
                false => Err(Unwritten::Cancelled),
            }
        };
        ArchiveJob::rewriting_as("reprisefs-add-to-zip", (zip, failure), wake, body)
    }

    /// New in the folder `under` of the zip `zip` on a thread: `made`, empty and named past what
    /// that folder holds when the job runs, is made in a private folder and added as a fresh
    /// name ([`Over::Fresh`]). Its events are [`ArchiveJob::add_to_zip`]'s.
    pub fn make_in_zip(
        zip: PathBuf,
        under: PathBuf,
        made: Made,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        ArchiveJob::rewriting("reprisefs-make-in-zip", zip, wake, move |zip, m| {
            Ok(for_undo(zip, make(zip, &under, made, m)?, true))
        })
    }

    /// Writes `bytes` over the file `inner` of the zip `zip` on a thread, keeping the entry's
    /// mode: the save of a file opened out of a compressed folder, refused past [`UPDATE_MOST`].
    /// Once the zip holds it, the read-only archive `copy` the file was opened from is written
    /// again ([`crate::archivecopy::rewrite_copy`]), and the Deletes in the file it read that
    /// `undo` holds may put their entries back into the new one
    /// ([`crate::undo::SharedUndo::explain`]). Its events are [`ArchiveJob::add_to_zip`]'s.
    pub fn update_entry(
        zip: PathBuf,
        inner: PathBuf,
        bytes: Vec<u8>,
        copy: Option<PathBuf>,
        undo: crate::undo::SharedUndo,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        ArchiveJob::rewriting("reprisefs-update-zip", zip, wake, move |zip, m| {
            let rewrote = update(zip, &inner, &bytes, m)?;
            undo.explain(&[(zip.to_path_buf(), rewrote)]);
            if let Some(copy) = &copy
                && let Err(e) = crate::archivecopy::rewrite_copy(copy, &bytes)
            {
                log::warn!("reprisefs: cannot rewrite the copy {}: {e}", copy.display());
            }
            Ok(ForUndo::Nothing)
        })
    }

    /// Deletes the entries `roots` of the zip `zip`, with everything below them, on a thread: a
    /// zip with other hard links, or a root that is or holds a link, is refused. With
    /// [`Keep::Copy`] it first copies what it takes out and deletes nothing unless that copy holds
    /// exactly it: then it pushes the entry owning the copy itself, and lands with no undo. While
    /// the history keeps the push out ([`crate::undo::SharedUndo::push_owned`]) the job shows
    /// [`Phase::Waiting`] and logs where the copy waits, which a process killed meanwhile leaves
    /// there until the next session starts. When the history takes no push it lands with a
    /// barrier and an [`ArchiveEvent::Failed`] naming where the copy is kept ([`unrecorded`]).
    /// When no copy can be made, or [`delete_undo`] refuses one, it sends
    /// [`ArchiveEvent::Unkept`] instead of landing. [`Keep::ForGood`]'s undo is a barrier. Its
    /// other events are [`ArchiveJob::add_to_zip`]'s.
    pub fn delete_in_zip(
        zip: PathBuf,
        roots: Vec<PathBuf>,
        keep: Keep,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let body = move |zip: &Path, m: &Arc<Meter>, _: &dyn Fn(ArchiveEvent) -> bool| {
            let undo = match &keep {
                Keep::Copy(undo) => Some(undo),
                Keep::ForGood => None,
            };
            let dir = match undo {
                Some(undo) => Some(undo.kept_dir().ok_or_else(|| {
                    Unwritten::Unkept(NoUndo::Unkept(tr!("archive-copy-no-folder")))
                })?),
                None => None,
            };
            match (delete(zip, &roots, dir.as_deref(), m)?, undo) {
                ((Wrote::Deleted(kept, file), rewrote), Some(undo)) => {
                    let copy = kept.copy.clone();
                    let entry = crate::undo::Undoable::InZip {
                        zip: zip.to_path_buf(),
                        rewrote,
                        wrote: ZipUndo::Deleted(kept),
                    };
                    // Held locked until it is named or set out, so no forget takes it.
                    let waiting = || {
                        log::warn!(
                            "reprisefs: what a Delete took out of {} waits in {} for the undo \
                             history",
                            zip.display(),
                            copy.display()
                        );
                        m.set_phase(Phase::Waiting);
                    };
                    let pushed = undo.push_owned(entry, waiting);
                    m.set_phase(Phase::Finishing);
                    let note = (!pushed).then(|| unrecorded(&copy, zip));
                    file.keep();
                    match note {
                        None => Ok((ForUndo::Nothing, None)),
                        note => Ok((ForUndo::Barrier, note)),
                    }
                }
                (wrote, _) => Ok((for_undo(zip, wrote, false), None)),
            }
        };
        ArchiveJob::rewriting_as("reprisefs-delete-in-zip", (zip, failure), wake, body)
    }

    /// Renames the entry `from` of the zip `zip`, and everything below it, to `name` in its
    /// folder, on a thread, each entry keeping its bytes and mode: refused when that folder holds
    /// `name` or `from` is or holds a link. Its undo renames it back. Its events are
    /// [`ArchiveJob::add_to_zip`]'s.
    pub fn rename_in_zip(
        zip: PathBuf,
        from: PathBuf,
        name: OsString,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        ArchiveJob::rewriting("reprisefs-rename-in-zip", zip, wake, move |zip, m| {
            Ok(for_undo(zip, rename(zip, &from, &name, m)?, false))
        })
    }

    /// Rewrites the zip `zip` with every file written again as `password` says, on a thread, as
    /// the module says; [`refused`] and a wrong old password refuse it. Its events are
    /// [`ArchiveJob::add_to_zip`]'s, the undo a [`ForUndo::Barrier`], as an undo recorded before
    /// it would match the files written again; a cancelled job leaves the zip as it was.
    pub fn password(zip: PathBuf, password: Password, wake: impl Fn() + Send + 'static) -> Self {
        let rekey = password.rekey();
        ArchiveJob::rewriting_as(
            "reprisefs-zip-password",
            (zip, move |zip: &Path, why: &str| {
                key_failure(rekey, zip, why)
            }),
            wake,
            move |zip, m, _| rekeyed(zip, &password, m).map(|()| (ForUndo::Barrier, None)),
        )
    }

    fn rewriting(
        name: &str,
        zip: PathBuf,
        wake: impl Fn() + Send + 'static,
        body: impl FnOnce(&Path, &Arc<Meter>) -> Result<ForUndo, Unwritten> + Send + 'static,
    ) -> Self {
        let body = move |zip: &Path, m: &Arc<Meter>, _: &dyn Fn(ArchiveEvent) -> bool| {
            body(zip, m).map(|undo| (undo, None))
        };
        ArchiveJob::rewriting_as(name, (zip, failure), wake, body)
    }

    /// [`ArchiveJob::rewriting`], `fail` wording its error box; a body that lands may give a
    /// sentence for a box after it, sent as an [`ArchiveEvent::Failed`], and send events before it.
    fn rewriting_as(
        name: &str,
        (zip, fail): (PathBuf, impl Fn(&Path, &str) -> String + Send + 'static),
        wake: impl Fn() + Send + 'static,
        body: impl FnOnce(
            &Path,
            &Arc<Meter>,
            &dyn Fn(ArchiveEvent) -> bool,
        ) -> Result<(ForUndo, Option<String>), Unwritten>
        + Send
        + 'static,
    ) -> Self {
        let meter = Arc::new(Meter::default());
        let watched = meter.clone();
        ArchiveJob::on_thread(name, meter, wake, move |_, send| {
            let (ev, then) = match body(&zip, &watched, send) {
                Ok((undo, note)) => (
                    Some(ArchiveEvent::Landed {
                        index: 0,
                        into: zip.clone(),
                        undo,
                    }),
                    note.map(|text| ArchiveEvent::Failed {
                        index: 0,
                        text,
                        why: None,
                    }),
                ),
                Err(Unwritten::Cancelled) => (None, None),
                Err(Unwritten::Unkept(no_undo)) => (Some(ArchiveEvent::Unkept { no_undo }), None),
                Err(e) => (
                    Some(ArchiveEvent::Failed {
                        index: 0,
                        text: fail(&zip, &e.why()),
                        why: None,
                    }),
                    None,
                ),
            };
            for ev in ev.into_iter().chain(then) {
                if !send(ev) {
                    return;
                }
            }
            send(ArchiveEvent::Finished);
        })
    }
}

/// What the box after a Delete whose entry the history did not take says: the copy `copy` of
/// what it took out of `zip`, which nothing names now, is set beside the zip ([`edits::set_out`])
/// or, failing that, left where it is until the next session's
/// [`crate::undo::SharedUndo::forget`].
fn unrecorded(copy: &Path, zip: &Path) -> String {
    let (kept, copy) = match edits::set_out(copy, zip) {
        Ok(out) => ("out", out),
        Err(e) => {
            log::warn!("reprisefs: cannot move {} out: {e}", copy.display());
            ("cache", copy.to_path_buf())
        }
    };
    let copy = copy.display().to_string();
    tr!("archive-delete-unrecorded", kept = kept, copy = copy)
}

/// [`ArchiveJob::make_in_zip`]'s rewrite: the name picked from the listing the rewrite reads,
/// past the links and devices it leaves out too, the item made in a private folder removed when
/// the rewrite ends.
fn make(
    zip: &Path,
    under: &Path,
    made: Made,
    m: &Arc<Meter>,
) -> Result<(Wrote, Rewrote), Unwritten> {
    let stage = Scratch::new(&Store::of(zip)).map_err(|e| Unwritten::Failed(io(e)))?;
    let mut pick = |old: &[Entry], left_out: &HashSet<PathBuf>| {
        let held = archive::children(old, under).into_iter().map(|c| c.name);
        let linked = (left_out.iter())
            .filter(|p| p.parent() == Some(under))
            .filter_map(|p| p.file_name().map(OsStr::to_owned));
        let existing: Vec<String> = (held.chain(linked))
            .map(|n| n.to_string_lossy().into_owned())
            .collect();
        let name = match made {
            Made::Folder => crate::names::new_folder_name(&existing),
            Made::TextDocument => crate::names::new_text_document_name(&existing),
            Made::Zip => crate::names::new_compressed_folder_name(&existing),
        };
        let path = stage.path().join(&name);
        match made {
            Made::Folder => std::fs::create_dir(&path),
            Made::TextDocument => std::fs::write(&path, b""),
            Made::Zip => std::fs::write(&path, EMPTY_ZIP),
        }
        .map_err(io)?;
        Ok(vec![Adding {
            dir: stage.path().to_path_buf(),
            names: vec![name.into()],
            under: under.to_path_buf(),
            over: Over::Fresh,
        }])
    };
    rewrite_keeping(zip, &mut pick, m, Bound::default(), PLAIN)
}

/// [`ArchiveJob::update_entry`]'s rewrite: `bytes` staged in a private folder as `inner`, given
/// the mode of the entry it replaces.
fn update(zip: &Path, inner: &Path, bytes: &[u8], m: &Arc<Meter>) -> Result<Rewrote, Unwritten> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let failed = |why: String| Unwritten::Failed(why);
    let io = |e: std::io::Error| failed(io(e));
    if !plain(inner) {
        return Err(failed(tr!("archive-unread")));
    }
    open_zip(zip).map_err(failed)?;
    if bytes.len() as u64 > UPDATE_MOST {
        return Err(failed(too_large(bytes.len() as u64, UPDATE_MOST)));
    }
    let store = Store::of(zip);
    let stage = Scratch::new(&store).map_err(io)?;
    let size = bytes.len() as u64;
    if store != Store::Cache && size > archive::make_room(stage.path(), size, zip) {
        let size = crate::props::short_size(size);
        return Err(failed(tr!("archive-no-room", size = size)));
    }
    let to = stage.path().join(inner);
    if let Some(parent) = to.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(io)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&to)
        .map_err(io)?;
    file.write_all(bytes).map_err(io)?;
    drop(file);
    let adding = Adding {
        dir: stage.path().to_path_buf(),
        names: vec![inner.to_path_buf()],
        under: PathBuf::new(),
        over: Over::Replaces,
    };
    let bound = Bound {
        most: Some(UPDATE_MOST),
        deadline: None,
    };
    let writes = Writes::Adds {
        keep_modes: true,
        shown: None,
        asks: None,
    };
    rewrite_keeping(zip, &mut |_, _| Ok(vec![adding.clone()]), m, bound, writes).map(|(_, r)| r)
}

/// What a Delete inside a zip does for Undo.
#[derive(Clone)]
pub enum Keep {
    /// It keeps a copy of what it takes out in the history's folder and records an entry there.
    Copy(crate::undo::SharedUndo),
    /// It removes for good, as its Confirm box said, and clears the history.
    ForGood,
}

/// [`ArchiveJob::delete_in_zip`]'s rewrite, keeping a copy for Undo in a file in `keep`.
fn delete(
    zip: &Path,
    roots: &[PathBuf],
    keep: Option<&Path>,
    m: &Arc<Meter>,
) -> Result<(Wrote, Rewrote), Unwritten> {
    let mut pick = |_: &[Entry], _: &HashSet<PathBuf>| Ok(Vec::new());
    let writes = Writes::Delete { roots, keep };
    match rewrite_keeping(zip, &mut pick, m, Bound::default(), writes)? {
        (Wrote::Unkept(no), _) => Err(Unwritten::Unkept(no)),
        wrote => Ok(wrote),
    }
}

/// [`ArchiveJob::rename_in_zip`]'s rewrite.
fn rename(
    zip: &Path,
    from: &Path,
    name: &OsStr,
    m: &Arc<Meter>,
) -> Result<(Wrote, Rewrote), Unwritten> {
    let bytes = name.as_bytes();
    if bytes.contains(&b'/') || bytes.contains(&0) || !plain(Path::new(name)) {
        return Err(Unwritten::Failed(tr!("archive-rename-bad")));
    }
    if bytes.contains(&b'\\') {
        return Err(Unwritten::Failed(tr!("archive-rename-backslash")));
    }
    let to = from.with_file_name(name);
    let mut pick = |_: &[Entry], _: &HashSet<PathBuf>| Ok(Vec::new());
    let writes = Writes::Rename {
        from,
        to: &to,
        now: None,
    };
    rewrite_keeping(zip, &mut pick, m, Bound::default(), writes)
}

/// The undo of a Delete that left `kept` in `zip`: its copy's entries added back, refused unless
/// the copy holds exactly them and nothing in the zip took their place; the copy is removed once
/// they are back.
pub(crate) fn put_back(zip: &Path, kept: &Kept, m: &Arc<Meter>) -> Result<Rewrote, Unwritten> {
    let mut pick = |_: &[Entry], _: &HashSet<PathBuf>| Ok(Vec::new());
    let (_, rewrote) = rewrite_keeping(zip, &mut pick, m, Bound::default(), Writes::Back(kept))?;
    if let Err(e) = std::fs::remove_file(&kept.copy) {
        log::warn!("reprisefs: cannot remove {}: {e}", kept.copy.display());
    }
    Ok(rewrote)
}

/// The undo of a Rename of `from` in `zip` to what `now` fingerprints: renamed back, refused
/// unless the entries there are still what `now` says and `from` is free.
pub(crate) fn rename_back(
    zip: &Path,
    from: &Path,
    now: &Entries,
    m: &Arc<Meter>,
) -> Result<Rewrote, Unwritten> {
    let Some(at) = now.roots.first() else {
        return Err(Unwritten::Failed(tr!("archive-unread")));
    };
    let mut pick = |_: &[Entry], _: &HashSet<PathBuf>| Ok(Vec::new());
    let writes = Writes::Rename {
        from: at,
        to: from,
        now: Some(now),
    };
    rewrite_keeping(zip, &mut pick, m, Bound::default(), writes).map(|(_, r)| r)
}

/// [`ArchiveJob::password`]'s rewrite.
fn rekeyed(zip: &Path, password: &Password, m: &Arc<Meter>) -> Result<(), Unwritten> {
    let mut pick = |_: &[Entry], _: &HashSet<PathBuf>| Ok(Vec::new());
    rewrite_keeping(zip, &mut pick, m, Bound::default(), Writes::Key(password)).map(|_| ())
}

/// The most items a write into a zip may add at its top and still record an undo entry, and the
/// most bytes their paths may take; past either it clears the history instead, so an entry stays
/// small.
pub const MOST_ROOTS: usize = 64;
const MOST_ROOT_BYTES: usize = 16 << 10;

/// What a write into a zip added, for its Undo ([`crate::undo::Undoable::InZip`]): the topmost
/// entries it added (`roots`), none of which the zip held before, so everything at or below them
/// is new, with the count of those entries and their [`fingerprint`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entries {
    pub roots: Vec<PathBuf>,
    pub count: u64,
    pub digest: u64,
}

/// What a write into a zip did, for its Undo ([`crate::undo::Undoable::InZip`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZipUndo {
    /// A paste, drop or New (`made`) put `added` in: Undo takes it out ([`take_out`]).
    Added { added: Entries, made: bool },
    /// A Delete took entries out: Undo puts them back from its copy ([`put_back`]).
    Deleted(Kept),
    /// The entry `from` was renamed to the one `now` fingerprints: Undo renames it back
    /// ([`rename_back`]).
    Renamed { from: PathBuf, now: Entries },
}

/// What a rewrite leaves for Undo.
#[derive(Debug)]
enum Wrote {
    Nothing,
    Added(Entries),
    /// The entries a Delete took out, and their copy until a history entry owns it.
    Deleted(Kept, edits::KeptFile),
    Renamed {
        from: PathBuf,
        now: Entries,
    },
    /// Undo cannot take it back: it replaced a file the zip held, added more than [`MOST_ROOTS`]
    /// or [`MOST_ROOT_BYTES`], or its entries did not read back; or a Delete removed for good.
    Unrecorded,
    /// Nothing written: a Delete Undo was to take back could not keep its copy.
    Unkept(NoUndo),
}

/// The undo entry of a rewrite of `zip` that `wrote`, by New when `made`; a rewrite Undo cannot
/// take back is a barrier, so Undo never reaches past it.
fn for_undo(zip: &Path, (wrote, rewrote): (Wrote, Rewrote), made: bool) -> ForUndo {
    let wrote = match wrote {
        Wrote::Nothing => return ForUndo::Rewrote(zip.to_path_buf(), rewrote),
        Wrote::Unkept(_) => return ForUndo::Nothing,
        // A copy no entry owns goes with its file.
        Wrote::Unrecorded | Wrote::Deleted(..) => return ForUndo::Barrier,
        Wrote::Added(added) => ZipUndo::Added { added, made },
        Wrote::Renamed { from, now } => ZipUndo::Renamed { from, now },
    };
    ForUndo::Entry(Box::new(crate::undo::Undoable::InZip {
        zip: zip.to_path_buf(),
        rewrote,
        wrote,
    }))
}

/// The entries of `held` at or below `roots`, and a fingerprint of them: each one's path, kind,
/// CRC-32 and size, summed so their order does not count. A rewrite copies an entry it keeps
/// with the same CRC and size, so a later write elsewhere in the zip leaves it alone.
fn fingerprint<'a>(held: &'a [archive::Stored], roots: &[PathBuf]) -> (Vec<&'a Path>, u64) {
    let roots: HashSet<&Path> = roots.iter().map(PathBuf::as_path).collect();
    let mut digest = 0u64;
    let mut under = Vec::new();
    for h in held
        .iter()
        .filter(|h| h.path.ancestors().any(|a| roots.contains(a)))
    {
        let mut f = crate::undo::Fnv::default();
        f.write(h.path.as_os_str().as_bytes());
        f.write(&[0, u8::from(h.folder)]);
        f.write(&h.crc.to_le_bytes());
        f.write(&h.size.to_le_bytes());
        digest = digest.wrapping_add(f.0);
        under.push(h.path.as_path());
    }
    (under, digest)
}

/// What a rewrite that wrote the zip `out` with `walked` and `links` added leaves for Undo. `held`
/// is what the zip held before: its entries' paths and kinds, the folders above them, and the
/// folders above the links and other entries its listing leaves out (`left_out`).
fn recorded(
    out: &Path,
    (walked, links): (&[Listed], &[PathBuf]),
    held: &HashMap<&Path, Kind>,
    left_out: &HashSet<PathBuf>,
) -> Wrote {
    let replaced = (walked.iter())
        .any(|(p, k, _)| *k == Kind::File && held.get(p.as_path()) == Some(&Kind::File))
        || (links.iter()).any(|p| held.contains_key(p.as_path()) || left_out.contains(p));
    let added: HashSet<&Path> = (walked.iter().map(|(p, _, _)| p).chain(links))
        .map(PathBuf::as_path)
        .filter(|p| !held.contains_key(p))
        .collect();
    let mut roots: Vec<PathBuf> = (added.iter())
        .filter(|p| !p.parent().is_some_and(|d| added.contains(d)))
        .map(|p| p.to_path_buf())
        .collect();
    roots.sort();
    let bytes: usize = roots.iter().map(|r| r.as_os_str().len()).sum();
    if replaced || roots.len() > MOST_ROOTS || bytes > MOST_ROOT_BYTES {
        return Wrote::Unrecorded;
    }
    if added.is_empty() {
        return Wrote::Nothing;
    }
    let Some(now) = archive::zip_stored(out) else {
        return Wrote::Unrecorded;
    };
    let (under, digest) = fingerprint(&now, &roots);
    if under.len() != added.len() {
        return Wrote::Unrecorded;
    }
    Wrote::Added(Entries {
        roots,
        count: under.len() as u64,
        digest,
    })
}

/// The undo of a write that put `added` into `zip`: the zip rewritten without everything at or
/// below its roots, refused unless that is still exactly what the write put there.
pub(crate) fn take_out(zip: &Path, added: &Entries, m: &Arc<Meter>) -> Result<Rewrote, Unwritten> {
    let mut pick = |_: &[Entry], _: &HashSet<PathBuf>| Ok(Vec::new());
    rewrite_keeping(zip, &mut pick, m, Bound::default(), Writes::Out(added)).map(|(_, r)| r)
}

/// The paths a [`take_out`] of `added` from `zip` leaves out, or why it is refused.
fn taken_out(zip: &Path, added: &Entries) -> Result<HashSet<PathBuf>, String> {
    // One fingerprint covers every root, so only a single root can be named.
    let changed = || {
        let root = added.roots.first().and_then(|r| r.file_name());
        let name = root.unwrap_or_default().to_string_lossy();
        let zip = zip.file_name().unwrap_or_default().to_string_lossy();
        let roots = added.roots.len();
        tr!(
            "archive-undo-changed",
            roots = roots,
            name = &*name,
            zip = &*zip
        )
    };
    let held = archive::zip_stored(zip).ok_or_else(changed)?;
    let (under, digest) = fingerprint(&held, &added.roots);
    if (under.len() as u64, digest) != (added.count, added.digest) {
        return Err(changed());
    }
    Ok(under.into_iter().map(Path::to_path_buf).collect())
}

/// Why `rekey` is refused on the zip `zip`, read off its file and central directory without a
/// child: the error box's text, as the job words it. The job checks again on what it reads.
pub fn refused(zip: &Path, rekey: Rekey) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let why = match open_zip(zip) {
        Ok((_, meta)) => refusal(rekey, archive::zip_locks(zip).as_ref(), meta.nlink()),
        Err(why) => Some(why),
    }?;
    Some(key_failure(rekey, zip, &why))
}

/// Why `rekey` is refused on a zip whose central directory says `locks` (None when it does not
/// read), with `links` names.
fn refusal(rekey: Rekey, locks: Option<&archive::ZipLocks>, links: u64) -> Option<String> {
    let Some(locks) = locks else {
        return Some(tr!("archive-key-unread"));
    };
    let writes_key = rekey != Rekey::Remove;
    if rekey == Rekey::Add && locks.encrypted {
        return Some(tr!("archive-key-has-one"));
    }
    if rekey != Rekey::Add && !locks.encrypted {
        return Some(tr!("archive-key-has-none"));
    }
    // Another name of the zip would keep the old file.
    if links > 1 {
        return Some(tr!("archive-key-linked", doing = rekey.word()));
    }
    if locks.outside {
        return Some(tr!("archive-key-outside"));
    }
    // libarchive writes a link's target as the zip holds it: never encrypted, and never
    // decrypted.
    if locks.links {
        return Some(tr!("archive-key-links", doing = rekey.word()));
    }
    // libarchive writes an empty file without encryption.
    if writes_key && !locks.files {
        return Some(tr!("archive-key-no-files"));
    }
    if rekey != Rekey::Add && !locks.checkable {
        return Some(tr!("archive-key-unchecked"));
    }
    // bsdtar reads an entry before writing it, so the old password is the first it asks for
    // only when the first file with bytes is encrypted.
    if rekey == Rekey::Change && !locks.all_encrypted {
        return Some(tr!("archive-key-mixed"));
    }
    None
}

/// The error box's text for a write into `zip` that failed for `why`.
pub fn failure(zip: &Path, why: &str) -> String {
    let name = zip.file_name().unwrap_or_default().to_string_lossy();
    tr!("archive-update-failed", name = &*name, why = why)
}

/// The error box's text for `rekey` that failed on `zip` for `why`.
pub fn key_failure(rekey: Rekey, zip: &Path, why: &str) -> String {
    let name = zip.file_name().unwrap_or_default().to_string_lossy();
    tr!(
        "archive-key-failed",
        doing = rekey.word(),
        name = &*name,
        why = why
    )
}

/// A rewrite adding files with their own modes.
const PLAIN: Writes<'static> = Writes::Adds {
    keep_modes: false,
    shown: None,
    asks: None,
};

fn too_large(bytes: u64, most: u64) -> String {
    let (size, most) = (
        crate::props::short_size(bytes),
        crate::props::short_size_floor(most),
    );
    tr!("archive-update-too-large", size = size, most = most)
}

/// Cancels a meter once it has run, outside its pauses and its questions, for its deadline, unless
/// dropped first.
struct Watch {
    state: Arc<(Mutex<Watched>, Condvar)>,
}

struct Watched {
    left: Duration,
    done: bool,
    passed: bool,
}

impl Watch {
    fn start(m: Arc<Meter>, after: Duration) -> Watch {
        let state = Arc::new((
            Mutex::new(Watched {
                left: after,
                done: false,
                passed: false,
            }),
            Condvar::new(),
        ));
        let shared = state.clone();
        std::thread::spawn(move || {
            let (lock, cv) = &*shared;
            let Ok(mut held) = lock.lock() else {
                return;
            };
            let mut from = Instant::now();
            while !held.done {
                let now = Instant::now();
                if !m.paused() && !m.asking() {
                    held.left = held.left.saturating_sub(now - from);
                }
                from = now;
                if held.left.is_zero() {
                    held.passed = true;
                    m.cancel();
                    return;
                }
                let step = held.left.min(WATCH_EVERY);
                held = match cv.wait_timeout(held, step) {
                    Ok((h, _)) => h,
                    Err(_) => return,
                };
            }
        });
        Watch { state }
    }

    /// Gives the rewrite `after` more running time from now.
    fn reset(&self, after: Duration) {
        if let Ok(mut s) = self.state.0.lock() {
            s.left = after;
        }
        self.state.1.notify_all();
    }

    /// Whether the deadline passed and the meter was cancelled for it.
    fn passed(&self) -> bool {
        self.state.0.lock().is_ok_and(|s| s.passed)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Ok(mut s) = self.state.0.lock() {
            s.done = true;
        }
        self.state.1.notify_all();
    }
}

/// Whether `path` is relative and plain names only.
fn plain(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

/// One entry as the check of the rewritten zip compares it.
type Listed = (PathBuf, Kind, u64);

fn listed(e: &Entry) -> Listed {
    (e.path.clone(), e.kind, e.size)
}

/// Rewrites the zip `zip` with `adds` added ([`Adding`]), as the module says. Refused when `zip`
/// is a link, not a regular zip file this user owns, or encrypted; past [`MAX_ENTRIES`] entries,
/// `bound`, or what the zip's folder has room for. Cancelling `m` stops it. A rewrite that
/// renamed its zip into place has landed, however late.
pub fn rewrite(zip: &Path, adds: &[Adding], m: &Arc<Meter>, bound: Bound) -> Result<(), Unwritten> {
    rewrite_wrote(zip, adds, m, bound).map(|_| ())
}

fn rewrite_wrote(
    zip: &Path,
    adds: &[Adding],
    m: &Arc<Meter>,
    bound: Bound,
) -> Result<(Wrote, Rewrote), Unwritten> {
    rewrite_keeping(zip, &mut |_, _| Ok(adds.to_vec()), m, bound, PLAIN)
}

/// What a rewrite adds, picked from the zip's listing as the rewrite read it and the paths of the
/// entries that listing leaves out (links, devices).
type Pick<'a> = &'a mut dyn FnMut(&[Entry], &HashSet<PathBuf>) -> Result<Vec<Adding>, String>;

/// [`rewrite`] of what `pick` adds, as `writes` says.
fn rewrite_keeping(
    zip: &Path,
    pick: Pick,
    m: &Arc<Meter>,
    bound: Bound,
    writes: Writes,
) -> Result<(Wrote, Rewrote), Unwritten> {
    let forced = std::env::var(DEADLINE_ENV)
        .ok()
        .and_then(|s| s.parse().ok());
    #[cfg(test)]
    let forced = forced.or_else(|| tests::deadline_of(zip));
    let bound = Bound {
        deadline: forced.map(Duration::from_secs).or(bound.deadline),
        ..bound
    };
    // A save goes into the zip its file came out of, so it never follows the name to another.
    let stay = matches!(
        writes,
        Writes::Adds {
            keep_modes: true,
            ..
        }
    );
    let held = match open_held(zip, m, stay) {
        Ok(held) => held,
        Err(_) if m.cancelled() => return Err(Unwritten::Cancelled),
        Err(why) => return Err(Unwritten::Failed(why)),
    };
    let cpu = archive::cpu_secs(held.meta.len());
    let first = bound.deadline.unwrap_or(Duration::from_secs(2 * cpu));
    let watch = Watch::start(m.clone(), first);
    let wrote = rewrite_watched((zip, held), pick, (m, &watch), bound, writes, first);
    match wrote {
        Ok(wrote) => Ok(wrote),
        Err(_) if watch.passed() => Err(Unwritten::TooLong),
        Err(_) if m.cancelled() => Err(Unwritten::Cancelled),
        Err(why) => Err(Unwritten::Failed(why)),
    }
}

/// Each of `entries` by its path, the last one of a name listed twice.
fn by_path(entries: &[Entry]) -> HashMap<&Path, &Entry> {
    entries.iter().map(|e| (e.path.as_path(), e)).collect()
}

/// Every entry of `old` by its path, and each folder above one that the zip holds only by the
/// paths below it, the entries the listing leaves out (`left_out`) among them.
fn held_kinds<'a>(old: &'a [Entry], left_out: &'a HashSet<PathBuf>) -> HashMap<&'a Path, Kind> {
    let mut held: HashMap<&Path, Kind> = HashMap::new();
    for e in old {
        held.insert(&e.path, e.kind);
    }
    let paths = (old.iter().map(|e| e.path.as_path())).chain(left_out.iter().map(PathBuf::as_path));
    for p in paths {
        for a in p.ancestors().skip(1) {
            if a.as_os_str().is_empty() {
                break;
            }
            held.entry(a).or_insert(Kind::Folder);
        }
    }
    held
}

fn rewrite_watched(
    (zip, held): (&Path, Held),
    pick: Pick,
    (m, watch): (&Meter, &Watch),
    Bound { most, deadline }: Bound,
    writes: Writes,
    stale: Duration,
) -> Result<(Wrote, Rewrote), String> {
    let (keep_modes, password) = match writes {
        Writes::Adds { keep_modes, .. } => (keep_modes, None),
        Writes::Key(password) => (false, Some(password)),
        _ => (false, None),
    };
    // Another name of the zip would keep the old file.
    let linked = match writes {
        Writes::Key(p) => Some(tr!("archive-key-linked", doing = p.rekey().word())),
        Writes::Delete { .. } => Some(tr!("archive-delete-linked")),
        _ => None,
    };
    let old_key = password.and_then(Password::old_key);
    let new_key = password.and_then(Password::new_key);
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let Held {
        file,
        meta: before,
        lock: _held,
    } = held;
    if let Some(most) = most
        && before.len() > most
    {
        return Err(too_large(before.len(), most));
    }
    match password {
        None if archive::zip_encrypted(zip) => return Err(tr!("archive-locked")),
        None => {}
        Some(p) => {
            if let Some(why) = refusal(p.rekey(), archive::zip_locks(zip).as_ref(), before.nlink())
            {
                return Err(why);
            }
        }
    }
    if let Some(why) = linked.clone().filter(|_| before.nlink() > 1) {
        return Err(why);
    }
    let read = ZipFile::of(&before);
    let unkept = |no| {
        let rewrote = Rewrote { read, left: read };
        Ok((Wrote::Unkept(no), rewrote))
    };
    let mut left_out: HashSet<PathBuf> = HashSet::new();
    // How many more entries of the zip have a path that `left_out` holds.
    let mut more: HashMap<PathBuf, u64> = HashMap::new();
    let mut outside = false;
    let (old, count) = archive::list_counting(zip, old_key, m, &mut |p| match p {
        Some(p) if !left_out.insert(p.to_path_buf()) => {
            *more.entry(p.to_path_buf()).or_default() += 1;
        }
        Some(_) => {}
        None => outside = true,
    })?;
    let (mut adds, portal) = beneath_portal(pick(&old, &left_out)?)?;
    let held = held_kinds(&old, &left_out);
    let edit = match writes {
        Writes::Out(added) => edits::Edit {
            out: added.roots.clone(),
            taking: taken_out(zip, added)?,
            ..edits::Edit::default()
        },
        Writes::Delete { roots, .. } => edits::deleting(zip, roots, (&old, &held), &left_out)?,
        Writes::Back(kept) => edits::putting_back((kept, read), &held, &left_out, m)?,
        Writes::Rename { from, to, now } => {
            edits::renaming(zip, (from, to, now), &held, &left_out)?
        }
        Writes::Adds { .. } | Writes::Key(_) => edits::Edit::default(),
    };
    let taking = &edit.taking;
    // A pattern for a folder also takes `folder/../name`, which no listing shows.
    if outside && matches!(writes, Writes::Delete { .. } | Writes::Key(_)) {
        return Err(tr!("archive-key-outside"));
    }
    if let Some(p) = password
        && !left_out.is_empty()
    {
        return Err(tr!("archive-key-links", doing = p.rekey().word()));
    }
    if new_key.is_some() && !old.iter().any(|e| e.kind == Kind::File && e.size > 0) {
        return Err(tr!("archive-key-no-files"));
    }
    if let Some(key) = old_key
        && !archive::try_key(zip, key, m)?
    {
        return Err(archive::refusal(Some(key)));
    }
    let most_new = MAX_ENTRIES.saturating_sub(old.len() as u64);
    let mut surveyed = Surveyed::default();
    if let Writes::Adds {
        asks: Some(asks), ..
    } = writes
    {
        for a in &adds {
            let items: Vec<PathBuf> = a.names.iter().map(|n| a.dir.join(n)).collect();
            let entry = |p: &Path| {
                let inner = a.under.join(p.strip_prefix(&a.dir).ok()?);
                let stays = a.over == Over::Keeps && held.get(inner.as_path()) == Some(&Kind::File);
                (!stays).then_some(inner)
            };
            if let Err(e) = surveyed.look(&items, entry, m, asks.send) {
                if e == Failure::Cancelled {
                    m.cancel();
                }
                return Err(e.why());
            }
        }
        asks.left.replace(std::mem::take(&mut surveyed.left));
    }
    let skipped = &surveyed.skipped;
    let (walked, links) = walk(&mut adds, (&held, &left_out, skipped), m, most_new)?;
    if !skipped.is_empty() && walked.is_empty() && links.is_empty() {
        return Ok((Wrote::Nothing, Rewrote { read, left: read }));
    }
    let adds = adds.as_slice();
    let staged: HashSet<PathBuf> = match keep_modes {
        true => (adds.iter())
            .flat_map(|a| a.names.iter().map(|n| a.under.join(n)))
            .collect(),
        false => HashSet::new(),
    };
    let unders: HashSet<&Path> = (adds.iter())
        .flat_map(|a| a.under.ancestors())
        .filter(|a| !a.as_os_str().is_empty())
        .collect();
    let modes: HashMap<&Path, u32> = (old.iter())
        .filter(|e| e.kind == Kind::File && staged.contains(e.path.as_path()))
        .map(|e| (e.path.as_path(), e.mode))
        .collect();
    let kinds: HashMap<&Path, Kind> = walked.iter().map(|(p, k, _)| (p.as_path(), *k)).collect();
    let linked_in: HashSet<&Path> = links.iter().map(PathBuf::as_path).collect();
    let onto_folder = |p: &Path| held.get(p) == Some(&Kind::Folder);
    let clash = (walked.iter()).any(|(p, k, _)| held.get(p.as_path()).is_some_and(|h| h != k))
        || linked_in.iter().any(|p| onto_folder(p));
    // What the listing leaves out has no replace prompt, so no file or folder goes over it.
    let hidden = (walked.iter()).any(|(p, _, _)| left_out.contains(p));
    let through_file =
        (unders.iter()).any(|a| held.get(a) == Some(&Kind::File) || left_out.contains(*a));
    let taken = (adds.iter().filter(|a| a.over == Over::Fresh))
        .flat_map(|a| a.names.iter().map(|n| a.under.join(n)))
        .any(|p| held.contains_key(p.as_path()) || left_out.contains(&p));
    let twice = kinds.len() != walked.len()
        || linked_in.len() != links.len()
        || linked_in.iter().any(|p| kinds.contains_key(p));
    if clash || hidden || through_file || taken || twice {
        let folder = (walked.iter())
            .filter(|(_, k, _)| *k == Kind::File)
            .map(|(p, _, _)| p)
            .chain(&links)
            .any(|p| onto_folder(p));
        return Err(crate::ops::PutError::Occupied { folder }.to_string());
    }
    let adds_at = |p: &Path| kinds.contains_key(p) || linked_in.contains(p);
    if let Writes::Adds {
        shown: Some(shown), ..
    } = writes
    {
        let mut over: Vec<Entry> = (old.iter())
            .filter(|e| e.kind == Kind::File && adds_at(&e.path))
            .cloned()
            .collect();
        archive::sum_as_listed(zip, &mut over);
        let (over, shown) = (by_path(&over), by_path(shown));
        // A rewrite can give an entry it keeps another time or mode, never other bytes.
        let held = |e: &&Entry| (e.kind, e.size, e.crc);
        let unasked = (over.iter()).filter(|(path, e)| shown.get(*path).map(held) != Some(held(e)));
        if let Some((path, _)) = unasked.min_by_key(|(path, _)| **path) {
            let name = path.display().to_string();
            return Err(tr!("archive-update-unasked", name = name));
        }
    }
    for a in adds {
        for name in &a.names {
            if let Some(&mode) = modes.get(a.under.join(name).as_path()) {
                // bsdtar reads the staged file, so it keeps owner read and write.
                let mode = std::fs::Permissions::from_mode(mode & 0o777 | 0o600);
                std::fs::set_permissions(a.dir.join(name), mode).map_err(io)?;
            }
        }
    }
    let stays = |e: &Entry| !adds_at(&e.path) && !taking.contains(&e.path);
    let back = edit.back.as_ref().map_or(&[][..], |(_, l, _)| l.as_slice());
    let mut expected: Vec<Listed> = (old.iter())
        .filter(|e| stays(e))
        .map(|e| edit.moved(listed(e)))
        .chain(walked.iter().cloned())
        .chain(back.iter().cloned())
        .collect();
    let bytes = expected.iter().map(|e| e.2).fold(0u64, u64::saturating_add);
    if let Some(most) = most
        && bytes > most
    {
        return Err(too_large(bytes, most));
    }
    let out_most = out_most(bytes, &expected);
    let dir = match zip.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    if out_most > extract::Limits::of(dir).bytes {
        return Err(tr!(
            "archive-no-room",
            size = crate::props::short_size(out_most)
        ));
    }
    let keeping = match (writes, &edit.taken) {
        (
            Writes::Delete {
                keep: Some(dir), ..
            },
            Some(taken),
        ) => {
            if let Err(no) = edits::delete_undo(&old, &taken.roots) {
                return unkept(no);
            }
            Some((dir, taken))
        }
        (Writes::Delete { keep: Some(_), .. }, None) => {
            return unkept(NoUndo::Unkept(tr!("archive-unread")));
        }
        _ => None,
    };
    let kept_listed: Vec<Listed> = (old.iter())
        .filter(|e| keeping.is_some() && taking.contains(&e.path))
        .map(listed)
        .collect();
    let kept_bytes = (kept_listed.iter()).fold(0u64, |n, e| n.saturating_add(e.2));
    let mut budget = archive::cpu_secs(before.len().saturating_add(bytes));
    if password.is_some() {
        budget = budget.saturating_add(key_secs(count));
    }
    // The bar runs over the old password's check or a Delete's copy, then over the rewrite.
    let checked = match old_key {
        Some(_) => bytes,
        None => kept_bytes,
    };
    m.add_totals(Totals {
        bytes: checked.saturating_add(bytes),
        items: expected.len() as u64,
    });
    m.set_phase(Phase::Copying);
    if let Some(key) = old_key {
        if deadline.is_none() {
            watch.reset(Duration::from_secs(2 * budget));
        }
        m.set_current(zip.file_name().unwrap_or_default());
        let mut read = |n: u64| {
            m.settle(Totals {
                bytes: n.min(checked),
                items: 0,
            })
        };
        if !archive::decrypts_whole(&file, key, (budget, &mut read), m)? {
            return Err(tr!("archive-key-undecrypted"));
        }
    }
    let kept = match keeping {
        Some((into, taken)) => {
            let cpu = archive::cpu_secs(before.len().saturating_add(kept_bytes));
            if deadline.is_none() {
                watch.reset(Duration::from_secs(2 * cpu));
            }
            let total = Totals {
                bytes: kept_bytes,
                items: kept_listed.len() as u64,
            };
            match keep_copy(&file, into, (taken, &kept_listed), (cpu, total), m) {
                Ok(kept) => Some(kept),
                Err(why) if m.cancelled() || watch.passed() => return Err(why),
                Err(why) => {
                    log::warn!(
                        "reprisefs: a Delete in {} keeps no copy: {why}",
                        zip.display()
                    );
                    return unkept(NoUndo::Unkept(why));
                }
            }
        }
        None => None,
    };
    let rules = edit.rules()?;
    let copy = edit.back.as_ref().map(|(copy, _, _)| copy.as_path());
    let work = Scratch::new(&Store::of(zip)).map_err(io)?;
    sweep_temps(dir, zip, stale);
    let (out, tmp) = temp_beside(zip, &before).map_err(io)?;
    let tmp = Temp(tmp);
    if deadline.is_none() {
        watch.reset(Duration::from_secs(2 * budget));
    }
    let explicit: HashSet<&Path> = (old.iter().map(|e| e.path.as_path()))
        .chain(left_out.iter().map(PathBuf::as_path))
        .collect();
    let bytes_of = |p: &'_ Path| p.as_os_str().as_bytes().to_vec();
    let excluded: Vec<OsString> = (kinds.keys().chain(&linked_in))
        .filter(|p| explicit.contains(*p))
        .map(|p| archive::excluding(&bytes_of(p)))
        .chain((edit.out.iter()).map(|p| archive::excluding_below(&bytes_of(p))))
        .collect();
    // libarchive 3.8.10 reads an empty tar stream from a pipe as truncated, so a zip none of whose
    // entries stay is not read at all, and one that also takes nothing in is written empty.
    let links_gone: u64 = (left_out.iter())
        .filter(|p| linked_in.contains(p.as_path()) || taking.contains(*p))
        .map(|p| 1 + more.get(p).copied().unwrap_or(0))
        .sum();
    let keeps_old = match copy {
        Some(_) => count > 0,
        None => {
            (adds.is_empty() && taking.is_empty())
                || count > old.len() as u64 + links_gone
                || old.iter().any(stays)
        }
    };
    if keeps_old || !adds.is_empty() || copy.is_some() {
        // `run` takes the File it reads, and the rewrite still reads `file` after it.
        let input = file.try_clone().map_err(io)?;
        let argvs = match password {
            Some(_) => {
                let fd = std::os::fd::AsRawFd::as_raw_fd(&input);
                vec![keyed_stage(fd, new_key.is_some())]
            }
            None => {
                let excluded = keeps_old.then_some(excluded);
                // No entry of the zip starts with it, as the stage renames those that do.
                let mark = (0u64..)
                    .map(|n| format!("reprise-adding-{n}"))
                    .find(|n| {
                        let n = Path::new(n);
                        !held.contains_key(n) && !left_out.contains(n)
                    })
                    .unwrap_or_default();
                stages(&work, excluded, (adds, &mark), (&rules, copy))?
            }
        };
        // In the order the child asks: it reads an entry before it writes it.
        let keys: Vec<Key> = [old_key, new_key].into_iter().flatten().cloned().collect();
        let total = Totals {
            bytes,
            items: expected.len() as u64,
        };
        let sink = out.try_clone().map_err(io)?;
        run(
            &argvs,
            (input, sink),
            (&keys, &portal),
            (budget, out_most),
            Written {
                from: checked,
                total,
                packed: password.is_some(),
            },
            m,
        )
        .map_err(|why| extract::unwritten(why, dir, out_most))?;
        archive::unflag_bad_names(&out).map_err(io)?;
    } else {
        (&*out).write_all(&EMPTY_ZIP).map_err(io)?;
    }
    m.flush_wait(|| out.sync_all()).map_err(io)?;
    if password.is_some() && new_key.is_none() && archive::zip_encrypted(&tmp.0) {
        return Err(tr!("archive-update-mismatch"));
    }
    let listing = archive::list_keyed(&tmp.0, new_key, m)?;
    let mut got: Vec<Listed> = listing.iter().map(listed).collect();
    got.sort();
    expected.sort();
    if got != expected {
        return Err(tr!("archive-update-mismatch"));
    }
    if let Some(key) = new_key
        && !(archive::zip_sealed(&tmp.0) && archive::try_key(&tmp.0, key, m)?)
    {
        return Err(tr!("archive-update-mismatch"));
    }
    let mismatch = || tr!("archive-update-mismatch");
    let wrote = match writes {
        Writes::Delete { .. } => Wrote::Unrecorded,
        Writes::Back(kept) => {
            let stored = archive::zip_stored(&tmp.0).ok_or_else(mismatch)?;
            let (under, digest) = fingerprint(&stored, &kept.entries.roots);
            if (under.len() as u64, digest) != (kept.entries.count, kept.entries.digest) {
                return Err(mismatch());
            }
            Wrote::Nothing
        }
        Writes::Rename { from, to, now } => {
            let stored = archive::zip_stored(&tmp.0).ok_or_else(mismatch)?;
            let before = edit
                .renaming
                .as_ref()
                .map_or(&[][..], |(_, _, b)| b.as_slice());
            if !edits::renamed_whole(&stored, (to, before), (from, &old, &listing)) {
                return Err(mismatch());
            }
            let roots = vec![to.to_path_buf()];
            let (under, digest) = fingerprint(&stored, &roots);
            let now_at = Entries {
                count: under.len() as u64,
                digest,
                roots,
            };
            match now {
                Some(_) => Wrote::Nothing,
                None => Wrote::Renamed {
                    from: from.to_path_buf(),
                    now: now_at,
                },
            }
        }
        Writes::Adds { .. } | Writes::Key(_) | Writes::Out(_) => {
            recorded(&tmp.0, (&walked, &links), &held, &left_out)
        }
    };
    let unchanged = |now: &std::fs::Metadata| {
        if !now.is_file() || ZipFile::of(now) != read {
            return Err(tr!("archive-update-changed"));
        }
        // A name made for the zip meanwhile would keep the old file.
        match &linked {
            Some(why) if now.nlink() > 1 => Err(why.clone()),
            _ => Ok(()),
        }
    };
    unchanged(&std::fs::symlink_metadata(zip).map_err(io)?)?;
    #[cfg(test)]
    tests::reached(zip, tests::Hook::Renaming);
    if m.cancelled() {
        return Err(Failure::Cancelled.why());
    }
    let ours = out.metadata().map_err(io)?;
    replace((tmp, (ours.dev(), ours.ino())), zip, unchanged)?;
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = m.flush_wait(|| d.sync_all());
    }
    m.set_phase(Phase::Finishing);
    let rewrote = Rewrote {
        read,
        left: ZipFile::of(&ours),
    };
    let wrote = match (kept, edit.taken) {
        (Some(file), Some(taken)) => Wrote::Deleted(
            Kept {
                entries: taken,
                copy: file.path.clone(),
                zip: rewrote.left,
            },
            file,
        ),
        _ => wrote,
    };
    Ok((wrote, rewrote))
}

/// The most bytes a zip of `expected`, `bytes` of files, takes: their bytes, a little over for
/// compression that does not pay, headers and names.
fn out_most(bytes: u64, expected: &[Listed]) -> u64 {
    let names = (expected.iter())
        .map(|e| e.0.as_os_str().len() as u64)
        .fold(0u64, u64::saturating_add);
    bytes
        .saturating_add(bytes / 256)
        .saturating_add((expected.len() as u64).saturating_mul(ENTRY_OVERHEAD))
        .saturating_add(names.saturating_mul(2))
        .saturating_add(1 << 20)
}

/// A Delete's copy for Undo, in a new file in `dir`, of the entries of the zip held open as
/// `file` that `taken` fingerprints and `listing` names, written by one child under `cpu`
/// seconds, counting against `total`; refused when it cannot be made or holds anything else.
fn keep_copy(
    file: &std::fs::File,
    dir: &Path,
    (taken, listing): (&Entries, &[Listed]),
    (cpu, total): (u64, Totals),
    m: &Meter,
) -> Result<edits::KeptFile, String> {
    let argv = edits::keep_argv(&taken.roots);
    let (kept, out) = edits::KeptFile::new(dir).map_err(io)?;
    let most = out_most(total.bytes, listing);
    let others = edits::copies_size(dir);
    if others.saturating_add(most) > edits::COPIES_MOST {
        return Err(tr!(
            "archive-copy-full",
            size = crate::props::short_size(others)
        ));
    }
    if most > extract::Limits::of(dir).bytes {
        return Err(tr!(
            "archive-no-room",
            size = crate::props::short_size(most)
        ));
    }
    let input = file.try_clone().map_err(io)?;
    let sink = out.try_clone().map_err(io)?;
    run(
        &[argv],
        (input, sink),
        (&[], &[]),
        (cpu, most),
        Written {
            from: 0,
            total,
            packed: true,
        },
        m,
    )
    .map_err(|why| extract::unwritten(why, dir, most))?;
    archive::unflag_bad_names(&out).map_err(io)?;
    match edits::kept_whole(&kept.path, taken, listing, m) {
        true => Ok(kept),
        false => Err(tr!("archive-copy-mismatch")),
    }
}

/// Puts the temp file `tmp` (the file `ours`, by device and inode) in the place of `zip` while
/// `unchanged` holds for what `zip` names: the two swapped in one step and swapped back when what
/// came out fails it, so nothing renamed over the zip after the check is lost. A file system that
/// cannot swap gets a save's rename instead ([`crate::ops::rename_over`]), right after one more
/// check.
fn replace(
    (tmp, ours): (Temp, (u64, u64)),
    zip: &Path,
    unchanged: impl Fn(&std::fs::Metadata) -> Result<(), String>,
) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    match exchange(&tmp.0, zip) {
        Ok(()) => {}
        Err(e) if matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) => {
            unchanged(&std::fs::symlink_metadata(zip).map_err(io)?)?;
            let put = crate::ops::rename_over(&tmp.0, zip);
            std::mem::forget(tmp);
            return put.map_err(io);
        }
        Err(e) => return Err(io(e)),
    }
    // `tmp` names what the zip's name did; dropping it removes that file or, swapped back, ours.
    let out = std::fs::symlink_metadata(&tmp.0).map_err(io);
    let Err(why) = out.and_then(|now| unchanged(&now)) else {
        return Ok(());
    };
    if let Err(e) = exchange(&tmp.0, zip) {
        log::error!("reprisefs: cannot swap {} back: {e}", zip.display());
        return Err(kept_apart(tmp, zip));
    }
    let back = std::fs::symlink_metadata(&tmp.0).map(|m| (m.dev(), m.ino()));
    if back.ok() != Some(ours) {
        log::error!("reprisefs: {} is no longer this rewrite's", tmp.0.display());
        std::mem::forget(tmp);
    }
    Err(why)
}

/// What a rewrite says when the zip's name holds its output and the file it swapped out, which
/// is not the zip it read, cannot go back: that file renamed beside the zip under a free name the
/// sweep leaves alone, or else left where it is.
fn kept_apart(tmp: Temp, zip: &Path) -> String {
    let kept = match rename_beside(&tmp.0, zip) {
        Ok(free) => free,
        Err(e) => {
            log::error!("reprisefs: cannot rename {}: {e}", tmp.0.display());
            tmp.0.file_name().unwrap_or_default().to_owned()
        }
    };
    std::mem::forget(tmp);
    tr!(
        "archive-update-kept",
        kept = kept.to_string_lossy().into_owned()
    )
}

/// Renames `from`, in the folder of `zip`, to the first free name numbered from `zip`'s: that name.
fn rename_beside(from: &Path, zip: &Path) -> std::io::Result<OsString> {
    let dir = zip.parent().unwrap_or(Path::new("."));
    let name = zip.file_name().unwrap_or_default();
    let taken = |n: &OsStr| dir.join(n).symlink_metadata().is_ok();
    rename_free(from, (dir, name), taken)
}

/// Renames `from` to the first name in `dir` numbered from `name` that `taken` leaves free and
/// nothing took meanwhile ([`crate::ops::at::rename_free`]): that name.
fn rename_free(
    from: &Path,
    (dir, name): (&Path, &OsStr),
    taken: impl Fn(&OsStr) -> bool,
) -> std::io::Result<OsString> {
    use crate::ops::at::{c_path, cwd};
    let mut tried: Vec<OsString> = Vec::new();
    loop {
        let free = crate::names::first_free(name, |n| taken(n) || tried.iter().any(|t| t == n));
        if tried.contains(&free) {
            return Err(std::io::ErrorKind::AlreadyExists.into());
        }
        match crate::ops::at::rename_free(cwd(), &c_path(from)?, cwd(), &c_path(&dir.join(&free))?)
        {
            Ok(()) => return Ok(free),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => tried.push(free),
            Err(e) => return Err(e),
        }
    }
}

/// Swaps what the names `a` and `b` of one folder name, in one step (`RENAME_EXCHANGE`).
fn exchange(a: &Path, b: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if tests::NO_SWAP.get() {
        return Err(std::io::Error::from_raw_os_error(libc::EINVAL));
    }
    let a = crate::ops::at::c_path(a)?;
    let b = crate::ops::at::c_path(b)?;
    // SAFETY: both names are NUL-terminated and outlive the call.
    let r = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    match r {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// The zip a rewrite reads, opened once ([`open_zip`]), with its metadata and the descriptor
/// holding its lock.
struct Held {
    file: std::fs::File,
    meta: std::fs::Metadata,
    lock: Locked,
}

/// The zip at `zip` as [`open_zip`] opens it, held by the exclusive `flock` every rewrite takes on
/// it for its whole run, so rewrites of one zip run one after another. The lock is taken on a
/// second descriptor open to write, as NFS and CIFS grant an exclusive lock only to one. One that
/// waited reopens the file the rewrite before it put in place, unless it must `stay` with the
/// file it first opened. Cancelling `m` stops the wait.
fn open_held(zip: &Path, m: &Meter, stay: bool) -> Result<Held, String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let id = |m: &std::fs::Metadata| (m.dev(), m.ino());
    let mut first = None;
    loop {
        if m.cancelled() {
            return Err(Failure::Cancelled.why());
        }
        let (file, opened) = open_zip(zip)?;
        if stay && first.is_some_and(|f| f != id(&opened)) {
            return Err(tr!("archive-update-changed"));
        }
        first.get_or_insert(id(&opened));
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(zip)
            .map_err(io)?;
        if id(&lock.metadata().map_err(io)?) == id(&opened) {
            let lock = take_lock(lock, zip, m)?;
            let meta = file.metadata().map_err(io)?;
            let named = std::fs::symlink_metadata(zip).map_err(io)?;
            if id(&meta) == id(&named) {
                return Ok(Held { file, meta, lock });
            }
        }
        std::thread::sleep(HELD_EVERY);
    }
}

/// `lock` once this process holds the exclusive `flock` on it, waiting (as [`Phase::Waiting`])
/// while another rewrite holds it. Where the file system refuses locks, the rewrite goes on by the
/// swap's check alone.
fn take_lock(lock: std::fs::File, zip: &Path, m: &Meter) -> Result<Locked, String> {
    let mut waited = false;
    let held = loop {
        let again = lock.try_clone().map_err(io)?;
        match Locked::try_or_unheld(again, libc::LOCK_EX) {
            Ok(held) => break held,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(io(e)),
        }
        if m.cancelled() {
            return Err(Failure::Cancelled.why());
        }
        if !waited {
            waited = true;
            log::info!("reprisefs: a change to {} waits for another", zip.display());
            m.set_phase(Phase::Waiting);
        }
        // A refused try is headway for the job's watch; a flock stuck in the kernel is none.
        m.stir();
        #[cfg(test)]
        tests::reached(zip, tests::Hook::Waiting);
        std::thread::sleep(HELD_EVERY);
    };
    if waited {
        m.set_phase(Phase::Preparing);
    }
    Ok(held)
}

/// The temp file a rewrite of `zip` (as `before`) writes, locked while it lives: the zip's
/// xattrs and ACLs, then its group where this user may give it (else no group bits and no access
/// ACL), then its mode.
fn temp_beside(zip: &Path, before: &std::fs::Metadata) -> std::io::Result<(Locked, PathBuf)> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mut mode = before.mode() & 0o777;
    let (out, tmp) =
        crate::ops::create_temp_ending(zip, Some(Permissions::from_mode(0o600)), TEMP_SUFFIX)?;
    let made = (|| {
        let out = Locked::try_or_unheld(out, libc::LOCK_EX)?;
        // Copied while the temp file is still the owner's to write, before its mode.
        crate::ops::copy_xattrs(zip, &out);
        if std::os::unix::fs::fchown(&*out, None, Some(before.gid())).is_err()
            && out.metadata()?.gid() != before.gid()
        {
            mode &= !0o070;
            // SAFETY: the fd is open and the name is NUL-terminated.
            unsafe { libc::fremovexattr(out.as_raw_fd(), c"system.posix_acl_access".as_ptr()) };
        }
        crate::ops::take_mode(&out, Permissions::from_mode(mode))?;
        Ok(out)
    })();
    match made {
        Ok(out) => Ok((out, tmp)),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Clears away what rewrites left in the folder `dir` of `zip` as their process died or the drive
/// went away: this user's `.<name>.<tag>.zipwrite` files, of `zip` (its name cut as a long one is in
/// its temp names) or of any `.zip`, that no rewrite holds locked and nothing wrote to for `stale`.
/// A whole zip may be the only copy of its changes, so it gets a free name anyone sees, and stays
/// where that or reading it fails; one cut short is removed.
fn sweep_temps(dir: &Path, zip: &Path, stale: Duration) {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let own = (zip.file_name())
        .map(|n| crate::ops::temp_part(&n.to_string_lossy(), TEMP_SUFFIX).to_owned());
    let Ok(kids) = std::fs::read_dir(dir) else {
        return;
    };
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    for kid in kids.flatten() {
        let file = kid.file_name();
        let Some(of) = file.to_str().and_then(temp_of) else {
            continue;
        };
        let zip = match Some(of) == own.as_deref() {
            true => zip.to_path_buf(),
            false if of.to_ascii_lowercase().ends_with(".zip") => dir.join(of),
            false => continue,
        };
        let path = kid.path();
        if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            continue;
        }
        // NFS gives an exclusive lock only on a file open for writing.
        let Ok(f) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&path)
        else {
            continue;
        };
        let Ok(meta) = f.metadata() else {
            continue;
        };
        let idle = (meta.modified().ok()).and_then(|t| t.elapsed().ok());
        if !meta.is_file() || meta.uid() != me || idle.is_none_or(|t| t < stale) {
            continue;
        }
        let Ok(f) = Locked::try_new(f, libc::LOCK_EX) else {
            continue;
        };
        let whole = archive::zip_whole(&f);
        let same = std::fs::symlink_metadata(&path)
            .is_ok_and(|now| (now.dev(), now.ino()) == (meta.dev(), meta.ino()));
        if !same {
            continue;
        }
        let shown = path.display();
        let done = whole.and_then(|whole| match whole {
            true => rename_beside(&path, &zip).map(Some),
            false => std::fs::remove_file(&path).map(|()| None),
        });
        match done {
            Ok(Some(free)) => log::info!(
                "reprisefs: {shown} left by a rewrite is {} now",
                free.display()
            ),
            Ok(None) => log::info!("reprisefs: removed {shown} left by a rewrite"),
            Err(e) => log::warn!("reprisefs: {shown} left by a rewrite stays: {e}"),
        }
    }
}

/// The name of the file whose rewrite's temp file `name` is (`.<name>.<16 hex digits>.zipwrite`).
fn temp_of(name: &str) -> Option<&str> {
    let inner = name
        .strip_prefix('.')?
        .strip_suffix(TEMP_SUFFIX)?
        .strip_suffix('.')?;
    let (of, tag) = inner.rsplit_once('.')?;
    let tagged = tag.len() == 16 && tag.bytes().all(|b| b.is_ascii_hexdigit());
    (tagged && !of.is_empty()).then_some(of)
}

/// The zip at `zip` opened to read, never through a link, with its metadata: refused unless it
/// is a regular file this user owns and may write that starts as a zip does.
fn open_zip(zip: &Path) -> Result<(std::fs::File, std::fs::Metadata), String> {
    use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(zip)
        .map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP) => tr!("archive-update-not-own"),
            _ => io(e),
        })?;
    let meta = file.metadata().map_err(io)?;
    // SAFETY: geteuid has no preconditions.
    if !meta.is_file() || meta.uid() != unsafe { libc::geteuid() } {
        return Err(tr!("archive-update-not-own"));
    }
    if meta.mode() & 0o200 == 0 {
        return Err(tr!("archive-update-read-only"));
    }
    let mut head = [0u8; 4];
    let read = file.read_exact_at(&mut head, 0);
    if read.is_err() || !zip_head(&head) {
        return Err(tr!("archive-update-not-zip"));
    }
    Ok((file, meta))
}

/// The temp file a rewrite writes, removed unless it was renamed over the zip; once swapped with
/// the zip, the old zip.
struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.0) {
            log::warn!("reprisefs: cannot remove {}: {e}", self.0.display());
        }
    }
}

/// `adds` with each folder under the document portal's root opened as [`crate::ops::open_source`]
/// opens it and named by its descriptor (`/proc/self/fd/N`), which the chain keeps open.
fn beneath_portal(
    mut adds: Vec<Adding>,
) -> Result<(Vec<Adding>, Vec<std::os::fd::OwnedFd>), String> {
    use std::os::fd::AsRawFd;
    let root = crate::dropdata::document_root();
    let mut held = Vec::new();
    for a in adds.iter_mut().filter(|a| a.dir.starts_with(&root)) {
        let dir = crate::ops::open_source(&a.dir, libc::O_PATH | libc::O_DIRECTORY).map_err(io)?;
        a.dir = format!("/proc/self/fd/{}", dir.as_raw_fd()).into();
        held.push(dir);
    }
    Ok((adds, held))
}

/// The files and folders under `adds` as the rewritten zip lists them: regular files with their
/// sizes and folders, by their paths in the zip; and, apart, the paths of the links, which are not
/// followed and which the listing leaves out. Refused past `most` entries or at a name holding a
/// `\`, which zip readers take as a folder separator; cancelling `m` stops it. Each adding gets
/// the name of each item it adds, down to the last folder's ([`stages`]): none of those `skipped`,
/// nor, when it keeps the zip's files, of those `held` in the zip and the links there (`left_out`).
fn walk(
    adds: &mut [Adding],
    (held, left_out, skipped): (&HashMap<&Path, Kind>, &HashSet<PathBuf>, &HashSet<PathBuf>),
    m: &Meter,
    most: u64,
) -> Result<(Vec<Listed>, Vec<PathBuf>), String> {
    let (mut out, mut links) = (Vec::new(), Vec::new());
    for a in adds {
        let under = a.under.as_os_str().is_empty() || plain(&a.under);
        if !under || !a.names.iter().all(|name| plain(name)) {
            return Err(tr!("archive-unread"));
        }
        let mut todo = a.names.clone();
        let mut adding = Vec::new();
        while let Some(name) = todo.pop() {
            if m.cancelled() {
                return Err(Failure::Cancelled.why());
            }
            let (path, inner) = (a.dir.join(&name), a.under.join(&name));
            if inner.as_os_str().as_bytes().contains(&b'\\') {
                return Err(tr!("zip-backslash", entry = inner.display().to_string()));
            }
            if skipped.contains(&inner) {
                continue;
            }
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                // One gone from its folder since it was listed.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && !a.names.contains(&name) => {
                    continue;
                }
                Err(_) => return Err(tr!("archive-missing")),
            };
            if a.over == Over::Keeps {
                let file = !meta.is_dir() && held.get(inner.as_path()) == Some(&Kind::File);
                if file || meta.is_symlink() && left_out.contains(&inner) {
                    continue;
                }
            }
            if meta.is_file() {
                out.push((inner, Kind::File, meta.len()));
            } else if meta.is_dir() {
                let kids = std::fs::read_dir(&path).map_err(io)?;
                for kid in kids {
                    todo.push(name.join(kid.map_err(io)?.file_name()));
                }
                out.push((inner, Kind::Folder, 0));
            } else if meta.is_symlink() {
                links.push(inner);
            } else {
                continue;
            }
            adding.push(name);
            if (out.len() + links.len()) as u64 > most {
                return Err(tr!("archive-too-many", most = MAX_ENTRIES));
            }
        }
        a.names = adding;
    }
    Ok((out, links))
}

/// Makes `at` in `work` a link to the folder `dir`.
fn link_at(work: &Scratch, at: &str, dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    let link = work.path().join(at);
    let parent = link.parent().unwrap_or(work.path());
    (std::fs::DirBuilder::new().recursive(true).mode(0o700))
        .create(parent)
        .map_err(io)?;
    std::os::unix::fs::symlink(dir, &link).map_err(io)
}

/// Writes `bytes` to the new file `name` in the private folder `work`.
fn write_list(work: &Scratch, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = work.path().join(name);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .map_err(io)?;
    f.write_all(bytes).map_err(io)?;
    Ok(path)
}

/// bsdtar's options that leave out what `patterns` match ([`archive::excluding`]). A folder it reads
/// from the disk goes with all below it, an archive's entry alone. The patterns go in a file in
/// `work` it reads by line, but one holding a line break goes on the command line.
pub(crate) fn leaving_out(
    work: &Scratch,
    patterns: impl Iterator<Item = OsString>,
) -> Result<Vec<OsString>, String> {
    let (mut argv, mut lines) = (Vec::new(), Vec::new());
    for p in patterns {
        let bytes = p.as_bytes();
        if bytes.contains(&b'\n') || bytes.contains(&b'\r') {
            argv.extend([OsString::from("--exclude"), p]);
        } else {
            lines.extend_from_slice(bytes);
            lines.push(b'\n');
        }
    }
    if !lines.is_empty() {
        argv.extend(["-X".into(), write_list(work, "exclude", &lines)?.into()]);
    }
    Ok(argv)
}

/// The chain's argument lists: the zip read as a pax stream (its own stdin) less what the patterns
/// `excluded` match, its names edited by the `-s` rules `rules`, unless that is `None`; and a last
/// stage writing the zip, which adds the names of `adds`, or without any the entries of the zip
/// `copy`. It reads each folder of `adds` through a link of its own in `work`, below a folder `mark`,
/// which a rule puts the folder of the zip in place of.
/// The names go by `-T` as NUL-ended lines, where neither `@` nor `-C` mean more. They are each
/// item it adds ([`walk`]), so the stage reads no folder: an `--exclude` there, for what is left
/// out, would leave the zip's own file of that path out of the stream too.
fn stages(
    work: &Scratch,
    excluded: Option<Vec<OsString>>,
    (adds, mark): (&[Adding], &str),
    (rules, copy): (&[OsString], Option<&Path>),
) -> Result<Vec<Vec<OsString>>, String> {
    let os = |s: &str| OsString::from(s);
    let mut argvs = Vec::new();
    if let Some(excluded) = excluded {
        let mut first: Vec<OsString> = ["bsdtar", "-c", "-f", "-", "--format", "pax"]
            .map(os)
            .into();
        first.extend(leaving_out(work, excluded.into_iter())?);
        first.extend(rules.iter().cloned());
        // The zip's stdin opened again by path, so bsdtar reads its central directory.
        first.push(os("@/proc/self/fd/0"));
        argvs.push(first);
    }
    if !adds.is_empty() {
        let mut names = Vec::new();
        let mut unders: Vec<&Path> = Vec::new();
        for (i, a) in adds.iter().enumerate() {
            let known = unders.iter().position(|u| *u == a.under);
            let at = known.unwrap_or(unders.len());
            if known.is_none() {
                unders.push(&a.under);
            }
            let from = format!("{mark}/{at}/{i}");
            link_at(work, &from, &a.dir)?;
            for n in &a.names {
                names.extend_from_slice(from.as_bytes());
                names.push(b'/');
                names.extend_from_slice(n.as_os_str().as_bytes());
                names.push(0);
            }
        }
        let list = write_list(work, "names", &names)?;
        let mut argv: Vec<OsString> = ["bsdtar", "-c", "-f", "-", "--format", "zip", "-n"]
            .map(os)
            .into();
        for (at, under) in unders.into_iter().enumerate() {
            argv.extend(edits::put_under(&format!("{mark}/{at}"), under)?);
        }
        let from = work.path().to_path_buf();
        argv.extend([os("-C"), from.into(), os("--null"), os("-T"), list.into()]);
        if !argvs.is_empty() {
            argv.push(os("@-"));
        }
        argvs.push(argv);
    }
    if adds.is_empty() {
        let mut last: Vec<OsString> = ["bsdtar", "-c", "-f", "-", "--format", "zip"]
            .map(os)
            .into();
        if !argvs.is_empty() {
            last.push(os("@-"));
        }
        if let Some(copy) = copy {
            if !copy.is_absolute() {
                return Err(tr!("archive-unread"));
            }
            let mut from = os("@");
            from.push(copy);
            last.push(from);
        }
        argvs.push(last);
    }
    if let Some(last) = argvs.last_mut() {
        // On stdout bsdtar pads the zip with NULs to a whole block; on a path it does not.
        last[3] = os("/proc/self/fd/1");
        last.insert(2, os("-v"));
    }
    Ok(argvs)
}

/// Entries per second of CPU time [`ArchiveJob::password`] allows for on top of the bytes: zip
/// AES derives a key per entry.
const KEYED_ENTRIES_PER_SEC: u64 = 100;

/// The seconds [`ArchiveJob::password`]'s child may spend deriving the keys of `entries`.
fn key_secs(entries: u64) -> u64 {
    entries.div_ceil(KEYED_ENTRIES_PER_SEC)
}

/// [`ArchiveJob::password`]'s one child: the zip read from its descriptor `zip`, which it keeps
/// open, every file written again, encrypted when `encrypt`.
fn keyed_stage(zip: std::os::fd::RawFd, encrypt: bool) -> Vec<OsString> {
    let os = |s: &str| OsString::from(s);
    let mut argv: Vec<OsString> = ["bsdtar", "-c", "-v", "-f", "/proc/self/fd/1", "--format"]
        .map(os)
        .into();
    argv.push(os("zip"));
    if encrypt {
        argv.extend([os("--options"), os(ENCRYPTION)]);
    }
    argv.push(format!("@/proc/self/fd/{zip}").into());
    argv
}

/// Runs the chain `argvs`, the first reading `zip`, the last writing `out` and stopped past
/// `out_most` bytes, each under `cpu` seconds, with the last one's entries on the bar `bar`.
/// Cancelling `m` kills them all; pausing it
/// stops the last, and the rest wait on their pipes. With `keys` the chain is [`keyed_stage`],
/// reading the keys on its stdin and the zip from the descriptor it names. Every child keeps
/// `keep` open ([`beneath_portal`]).
fn run(
    argvs: &[Vec<OsString>],
    (zip, out): (std::fs::File, std::fs::File),
    (keys, keep): (&[Key], &[std::os::fd::OwnedFd]),
    (cpu, out_most): (u64, u64),
    bar: Written,
    m: &Meter,
) -> Result<(), String> {
    #[cfg(test)]
    tests::ran(argvs);
    let mut kids: Vec<Child> = Vec::new();
    let mut drains = Vec::new();
    let zip_fd = std::os::fd::AsRawFd::as_raw_fd(&zip);
    let mut input = Stdio::from(zip);
    let mut out = Some(out);
    let mut last_err = None;
    let kill = |kids: &mut Vec<Child>| {
        for k in kids.iter_mut() {
            let _ = k.kill();
            let _ = k.wait();
        }
    };
    for (i, argv) in argvs.iter().enumerate() {
        let last = i + 1 == argvs.len();
        let output = match last {
            true => Stdio::from(out.take().ok_or_else(|| extract::no_pipe().why())?),
            false => Stdio::piped(),
        };
        let fsize = last.then_some(out_most);
        let env = |cmd: &mut std::process::Command| {
            cmd.env_remove("LANGUAGE").env("LC_ALL", "C.UTF-8");
            archive::limit(cmd, cpu, fsize);
            for fd in keep {
                archive::keep_open(cmd, std::os::fd::AsRawFd::as_raw_fd(fd));
            }
        };
        let spawned = match keys {
            [] => extract::spawn_io(argv, (input, output), env),
            keys => extract::spawn_keyed_io(argv, output, keys, |cmd| {
                env(cmd);
                archive::keep_open(cmd, zip_fd);
            }),
        };
        let mut child = match spawned {
            Ok(c) => c,
            Err(f) => {
                kill(&mut kids);
                return Err(f.why());
            }
        };
        let err = child.stderr.take();
        input = match child.stdout.take() {
            Some(o) => Stdio::from(o),
            None => Stdio::null(),
        };
        match (last, err) {
            (true, err) => last_err = err,
            (false, Some(mut err)) => drains.push(std::thread::spawn(move || {
                extract::tail(&mut err, STDERR_TAIL)
            })),
            (false, None) => {}
        }
        kids.push(child);
    }
    let Some(err) = last_err else {
        kill(&mut kids);
        return Err(extract::no_pipe().why());
    };
    let pids: Vec<u32> = kids.iter().map(Child::id).collect();
    let mut last = kids.pop().ok_or_else(|| extract::no_pipe().why())?;
    let (read, said) = extract::writing(&mut last, err, m, bar);
    if !matches!(read, Ok(true)) {
        let _ = last.kill();
        for &pid in &pids {
            // SAFETY: each pid is our own child, not yet reaped.
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        }
    }
    let mut statuses: Vec<_> = kids.iter_mut().map(Child::wait).collect();
    statuses.push(last.wait());
    let mut stderrs: Vec<Vec<u8>> = drains
        .into_iter()
        .map(|d| d.join().unwrap_or_default())
        .collect();
    stderrs.push(said);
    match read {
        Ok(true) => {}
        Ok(false) => return Err(Failure::Cancelled.why()),
        Err(e) => return Err(io(e)),
    }
    let last_failed = !matches!(statuses.last(), Some(Ok(s)) if s.success());
    let ends = statuses.len().saturating_sub(1);
    for (i, (status, stderr)) in statuses.into_iter().zip(&stderrs).enumerate() {
        match &status {
            // The last one's own error tells why it went.
            Ok(s) if i < ends && last_failed && extract::cut_off(s, stderr) => {}
            Ok(s) if s.success() => {}
            Ok(s) if archive::ran_out(s) => return Err(tr!("archive-update-too-long")),
            Ok(_) if archive::locked(stderr) => return Err(tr!("archive-locked")),
            Ok(_) => return Err(extract::said(stderr, &tr!("archive-unread"))),
            Err(_) => return status.map(|_| ()).map_err(io),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flock::tests::refuse;
    use crate::progress::Decision;

    /// Where a rewrite calls the hook a test set for its zip.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Hook {
        /// Another rewrite holds the zip.
        Waiting,
        /// The zip and its copy passed their checks: unless the rewrite is cancelled, the temp
        /// file takes the zip's place next.
        Renaming,
    }

    type Hooks = Vec<(PathBuf, Arc<dyn Fn(Hook) + Send + Sync>)>;

    static HOOKS: Mutex<Hooks> = Mutex::new(Vec::new());

    static DEADLINES: Mutex<Vec<(PathBuf, u64)>> = Mutex::new(Vec::new());

    thread_local! {
        pub(super) static NO_SWAP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// The patterns each child of this thread's last chain left entries out by.
        static RAN: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    pub(super) fn ran(argvs: &[Vec<OsString>]) {
        let patterns = |argv: &Vec<OsString>| {
            let list = argv.iter().skip_while(|a| *a != "-X").nth(1);
            list.map_or(0, |l| {
                std::fs::read(l).unwrap().split(|b| *b == b'\n').count() - 1
            })
        };
        RAN.set(argvs.iter().map(patterns).collect());
    }

    /// The seconds a test gives a rewrite of `zip`.
    pub(super) fn deadline_of(zip: &Path) -> Option<u64> {
        (DEADLINES.lock().unwrap().iter())
            .find(|(z, _)| z == zip)
            .map(|(_, secs)| *secs)
    }

    pub(super) fn reached(zip: &Path, at: Hook) {
        let hook = (HOOKS.lock().unwrap().iter())
            .find(|(z, _)| z == zip)
            .map(|(_, h)| h.clone());
        if let Some(hook) = hook {
            hook(at);
        }
    }

    /// Calls `hook` at each [`Hook`] a rewrite of `zip` reaches, until the guard drops.
    fn hook(zip: &Path, hook: impl Fn(Hook) + Send + Sync + 'static) -> impl Drop {
        struct Unhook(PathBuf);
        impl Drop for Unhook {
            fn drop(&mut self) {
                HOOKS.lock().unwrap().retain(|(z, _)| *z != self.0);
            }
        }
        HOOKS
            .lock()
            .unwrap()
            .push((zip.to_path_buf(), Arc::new(hook)));
        Unhook(zip.to_path_buf())
    }

    /// `a.zip` of the files `in_zip` (path, contents), with the folder `src` beside it holding the
    /// files `outside`; a contents of `-> target` makes a link.
    fn zip_of(in_zip: &[(&str, &str)], outside: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().expect("a temp dir");
        let fill = |dir: &Path, files: &[(&str, &str)]| {
            for (name, body) in files {
                let path = dir.join(name);
                std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
                match body.strip_prefix("-> ") {
                    Some(to) => std::os::unix::fs::symlink(to, &path).expect("a link"),
                    None => std::fs::write(&path, body).expect("write"),
                }
            }
        };
        let (made, src) = (t.path().join("made"), t.path().join("src"));
        std::fs::create_dir_all(&src).expect("mkdir");
        fill(&made, in_zip);
        fill(&src, outside);
        let zip = t.path().join("a.zip");
        let status = std::process::Command::new("bsdtar")
            .args(["-c", "--format", "zip", "-f"])
            .arg(&zip)
            .arg("-C")
            .arg(&made)
            .args(in_zip.iter().map(|(n, _)| n))
            .status()
            .expect("bsdtar runs");
        assert!(status.success());
        (t, zip)
    }

    fn meter() -> Arc<Meter> {
        Arc::new(Meter::default())
    }

    /// Pastes the items `names` of the folder `src` beside `zip` into its top.
    fn paste(zip: &Path, names: &[&str]) -> Result<Wrote, String> {
        pasting(zip, names).map(|(wrote, _)| wrote)
    }

    fn pasting(zip: &Path, names: &[&str]) -> Result<(Wrote, Rewrote), String> {
        let adds = [Adding {
            dir: zip.with_file_name("src"),
            names: names.iter().map(PathBuf::from).collect(),
            under: PathBuf::new(),
            over: Over::Replaces,
        }];
        rewrite_wrote(zip, &adds, &meter(), Bound::default()).map_err(|e| e.why())
    }

    fn pasted(zip: &Path, names: &[&str]) -> Entries {
        match paste(zip, names) {
            Ok(Wrote::Added(added)) => added,
            other => panic!("an undo entry, not {other:?}"),
        }
    }

    fn undo(zip: &Path, added: &Entries) -> Result<(), String> {
        take_out(zip, added, &meter())
            .map(|_| ())
            .map_err(|e| e.why())
    }

    /// Every entry the zip holds, links included, by path.
    fn held(zip: &Path) -> Vec<String> {
        let mut paths: Vec<String> = (archive::zip_stored(zip).unwrap_or_default().iter())
            .map(|s| s.path.display().to_string())
            .collect();
        paths.sort();
        paths
    }

    /// Rewrites `zip` by hand through bsdtar, `args` after the zip read in.
    fn by_hand(zip: &Path, args: &[&str]) {
        let out = zip.with_file_name("by-hand.zip");
        let status = std::process::Command::new("bsdtar")
            .args(["-c", "--format", "zip", "-f"])
            .arg(&out)
            .args(args)
            .arg(format!("@{}", zip.display()))
            .status()
            .expect("bsdtar runs");
        assert!(status.success());
        std::fs::rename(&out, zip).expect("rename");
    }

    const CHANGED: &str = "'n.txt' in a.zip has changed since it went in.";

    #[test]
    fn undoing_the_older_of_two_pastes_takes_out_its_own_entries_alone() {
        let (_t, zip) = zip_of(
            &[("kept.txt", "kept")],
            &[("one/a.txt", "a"), ("two.txt", "2")],
        );
        let older = pasted(&zip, &["one"]);
        let newer = pasted(&zip, &["two.txt"]);
        assert_eq!(held(&zip), ["kept.txt", "one", "one/a.txt", "two.txt"]);
        undo(&zip, &older).expect("the older paste comes out");
        assert_eq!(held(&zip), ["kept.txt", "two.txt"]);
        undo(&zip, &newer).expect("then the newer");
        assert_eq!(held(&zip), ["kept.txt"]);
    }

    #[test]
    fn a_paste_into_a_zip_holding_a_dot_entry_is_undone() {
        let (t, zip) = zip_of(&[("kept.txt", "kept")], &[("n.txt", "n")]);
        let status = std::process::Command::new("bsdtar")
            .args(["-c", "--format", "zip", "-f"])
            .arg(&zip)
            .arg("-C")
            .arg(t.path().join("made"))
            .arg(".")
            .status()
            .expect("bsdtar runs");
        assert!(status.success());
        let added = pasted(&zip, &["n.txt"]);
        assert_eq!(
            held(&zip),
            ["kept.txt", "n.txt"],
            "the ./ entry is not one of them"
        );
        undo(&zip, &added).expect("the paste comes out");
        assert_eq!(held(&zip), ["kept.txt"]);
    }

    #[test]
    fn undo_refuses_an_entry_saved_over_since_at_the_same_size() {
        let (_t, zip) = zip_of(&[("kept.txt", "kept")], &[("n.txt", "abc")]);
        let added = pasted(&zip, &["n.txt"]);
        update(&zip, Path::new("n.txt"), b"xyz", &meter()).expect("saved over");
        let before = std::fs::read(&zip).expect("read");
        assert_eq!(undo(&zip, &added), Err(CHANGED.to_string()));
        assert_eq!(
            std::fs::read(&zip).expect("read"),
            before,
            "the zip is left alone"
        );
    }

    #[test]
    fn undo_refuses_an_entry_gone_since() {
        let (_t, zip) = zip_of(&[("kept.txt", "kept")], &[("n.txt", "n"), ("o.txt", "o")]);
        let added = pasted(&zip, &["n.txt", "o.txt"]);
        by_hand(&zip, &["--exclude", "o.txt"]);
        let before = std::fs::read(&zip).expect("read");
        assert_eq!(
            undo(&zip, &added),
            Err("what went into a.zip with it has changed since.".to_string()),
            "two items share one fingerprint, so neither is named"
        );
        assert_eq!(
            std::fs::read(&zip).expect("read"),
            before,
            "the zip is left alone"
        );
    }

    #[test]
    fn an_item_holding_a_backslash_is_refused_before_the_zip_is_written() {
        let (_t, zip) = zip_of(
            &[("kept.txt", "kept")],
            &[("Docs/back\\slash.txt", "b"), ("top\\name.txt", "t")],
        );
        let before = std::fs::read(&zip).expect("read");
        assert_eq!(
            paste(&zip, &["Docs"]).err().as_deref(),
            Some("Docs/back\\slash.txt has a \\ in its name, which a zip reads as a folder.")
        );
        assert_eq!(
            paste(&zip, &["top\\name.txt"]).err().as_deref(),
            Some("top\\name.txt has a \\ in its name, which a zip reads as a folder.")
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before);
    }

    #[test]
    fn a_link_the_listing_leaves_out_is_never_pasted_over_nor_taken_out() {
        let (t, zip) = zip_of(&[("kept.txt", "kept"), ("n.txt", "-> kept.txt")], &[]);
        let src = t.path().join("src");
        std::fs::write(src.join("n.txt"), "n").expect("write");
        let before = std::fs::read(&zip).expect("read");
        assert_eq!(
            paste(&zip, &["n.txt"]).err().as_deref(),
            Some("There is already a file with the same name in this location."),
            "a file onto the link is refused"
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before);

        std::fs::create_dir(src.join("d")).expect("mkdir");
        std::fs::write(src.join("d/x.txt"), "x").expect("write");
        let added = pasted(&zip, &["d"]);
        std::os::unix::fs::symlink("x.txt", src.join("d/l")).expect("a link");
        by_hand(&zip, &["-C", src.to_str().expect("utf-8"), "d/l"]);
        let before = std::fs::read(&zip).expect("read");
        let refused = undo(&zip, &added).expect_err("a link went into the folder since");
        assert_eq!(refused, "'d' in a.zip has changed since it went in.");
        assert_eq!(std::fs::read(&zip).expect("read"), before);
        assert!(held(&zip).contains(&"d/l".to_string()), "the link stays");
    }

    #[test]
    fn a_paste_of_more_items_than_an_undo_entry_names_clears_undo_instead() {
        let names: Vec<String> = (0..=MOST_ROOTS).map(|i| format!("f{i}")).collect();
        let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "x")).collect();
        let (_t, zip) = zip_of(&[("kept.txt", "kept")], &files);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let wrote = pasting(&zip, &names).expect("written");
        assert!(matches!(wrote.0, Wrote::Unrecorded), "{wrote:?}");
        assert!(matches!(for_undo(&zip, wrote, false), ForUndo::Barrier));
    }

    #[test]
    fn a_pasted_link_goes_in_as_a_link_and_not_as_what_it_points_at() {
        let links = [
            ("ln", "-> big.txt"),
            ("dead", "-> gone"),
            ("big.txt", "target"),
        ];
        let (t, zip) = zip_of(&[("a.txt", "a")], &links);
        pasting(&zip, &["ln", "dead"]).expect("written");
        let out = t.path().join("out");
        std::fs::create_dir(&out).expect("mkdir");
        let status = std::process::Command::new("bsdtar")
            .args(["-x", "-f"])
            .arg(&zip)
            .arg("-C")
            .arg(&out)
            .status()
            .expect("bsdtar runs");
        assert!(status.success());
        let says = |n: &str| std::fs::read_link(out.join(n)).expect("a link");
        assert_eq!(
            (says("ln"), says("dead")),
            ("big.txt".into(), "gone".into())
        );
        assert!(!out.join("big.txt").exists());
        let target = std::fs::read_to_string(t.path().join("src/big.txt"));
        assert_eq!(target.expect("read"), "target");
    }

    #[test]
    fn a_pasted_link_replaces_what_has_its_path_and_undo_takes_a_new_one_out() {
        let outside = [("d/f.txt", "f"), ("d/l", "-> f.txt"), ("n.txt", "-> d")];
        let (_t, zip) = zip_of(&[("a", "a"), ("n.txt", "old")], &outside);
        let added = pasted(&zip, &["d"]);
        let with_d = ["a", "d", "d/f.txt", "d/l", "n.txt"];
        assert_eq!(held(&zip), with_d);
        undo(&zip, &added).expect("Undo takes the folder and its link out");
        assert_eq!(held(&zip), ["a", "n.txt"]);
        for _ in 0..2 {
            pasting(&zip, &["d"]).expect("written");
            assert_eq!(held(&zip), with_d);
        }

        let lists = |name: &str| {
            let listed = archive::list(&zip, &meter()).expect("a listing");
            listed.iter().any(|e| e.path == Path::new(name))
        };
        for (over, file) in [(Over::Keeps, true), (Over::Replaces, false)] {
            let adding = Adding {
                dir: zip.with_file_name("src"),
                names: vec!["n.txt".into(), "d".into()],
                under: PathBuf::new(),
                over,
            };
            rewrite(&zip, &[adding], &meter(), Bound::default()).expect("written");
            assert_eq!(
                (held(&zip), lists("n.txt")),
                (with_d.map(String::from).into(), file)
            );
        }
    }

    #[test]
    fn a_link_that_is_all_a_zip_holds_is_replaced_and_taken_out() {
        let (t, zip) = zip_of(&[("n.txt", "-> d")], &[("n.txt", "-> d")]);
        let src = t.path().join("src");
        by_hand(&zip, &["-C", src.to_str().expect("utf-8"), "n.txt"]);
        assert_eq!(
            held(&zip),
            ["n.txt", "n.txt"],
            "as two older pastes left it"
        );
        pasting(&zip, &["n.txt"]).expect("written");
        assert_eq!(
            (held(&zip), RAN.take().len()),
            (vec!["n.txt".to_string()], 1)
        );

        std::fs::write(&zip, EMPTY_ZIP).expect("write");
        let added = pasted(&zip, &["n.txt"]);
        undo(&zip, &added).expect("Undo takes it out");
        assert_eq!(held(&zip), [""; 0]);

        let (_t, zip) = zip_of(&[("n.txt/x", "x")], &[("n.txt", "-> d")]);
        assert_eq!(
            paste(&zip, &["n.txt"]).err().as_deref(),
            Some("There is already a folder with the same name in this location."),
        );
    }

    #[test]
    fn a_paste_that_replaced_a_zips_file_clears_undo_instead() {
        let (_t, zip) = zip_of(&[("a.txt", "old")], &[("a.txt", "new")]);
        let wrote = pasting(&zip, &["a.txt"]).expect("written");
        assert!(matches!(wrote.0, Wrote::Unrecorded), "{wrote:?}");
        assert!(matches!(for_undo(&zip, wrote, false), ForUndo::Barrier));
    }

    #[test]
    fn an_add_from_the_document_portal_follows_no_link_to_its_folder() {
        let (_t, zip) = zip_of(
            &[("d/x.txt", "x")],
            &[
                ("outside/key", "secret"),
                ("doc/abc/dir/mine.txt", "mine"),
                ("doc/abc/dir/link", "-> ../../../outside"),
            ],
        );
        let src = zip.with_file_name("src");
        crate::dropdata::DOCUMENT_ROOT.set(Some(src.join("doc")));
        let add = |dir: &str, name: &str, under: &str| {
            let adds = [Adding {
                dir: src.join(dir),
                names: vec![name.into()],
                under: under.into(),
                over: Over::Replaces,
            }];
            rewrite_wrote(&zip, &adds, &meter(), Bound::default()).map_err(|e| e.why())
        };
        let before = held(&zip);
        assert!(add("doc/abc/dir/link", "key", "").is_err());
        assert!(add("doc/abc/dir/link", "key", "d").is_err());
        assert_eq!(held(&zip), before, "nothing through the link went in");
        add("doc/abc/dir", "mine.txt", "").expect("a file in a document");
        add("doc/abc/dir", "mine.txt", "d").expect("into a folder of the zip");
        let now = held(&zip);
        assert!(now.contains(&"mine.txt".into()), "{now:?}");
        assert!(now.contains(&"d/mine.txt".into()), "{now:?}");
        add("outside", "key", "").expect("a folder outside the document portal");
    }

    #[test]
    fn a_zip_none_of_whose_entries_stay_is_read_by_no_stage() {
        let work = || Scratch::new(&Store::Cache).expect("a scratch folder");
        let adds = [Adding {
            dir: "/d".into(),
            names: vec!["a.txt".into()],
            under: PathBuf::new(),
            over: Over::Replaces,
        }];
        let reads = |argvs: &[Vec<OsString>]| -> Vec<bool> {
            (argvs.iter())
                .map(|a| a.iter().any(|w| w.as_bytes().starts_with(b"@")))
                .collect()
        };
        let adds = (&adds[..], "mark");
        let argvs = stages(&work(), None, adds, (&[], None)).expect("stages");
        assert_eq!(
            reads(&argvs),
            [false],
            "the one stage adds and reads no archive"
        );
        let argvs = stages(&work(), Some(Vec::new()), adds, (&[], None)).expect("stages");
        assert_eq!(
            reads(&argvs),
            [true, true],
            "a kept zip is read and passed on"
        );
    }

    fn events(job: ArchiveJob) -> Vec<ArchiveEvent> {
        answered(job, Decision::Abort)
    }

    /// The events of `job` until it ends, each question answered `answer`.
    fn answered(mut job: ArchiveJob, answer: Decision) -> Vec<ArchiveEvent> {
        let until = Instant::now() + Duration::from_secs(60);
        let mut events = Vec::new();
        while !job.is_finished() {
            assert!(Instant::now() < until, "the job ends");
            for ev in job.poll() {
                if matches!(ev, ArchiveEvent::Unread { .. }) {
                    job.meter().decide(answer);
                }
                events.push(ev);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        events
    }

    #[test]
    fn an_item_that_cannot_be_read_asks_once_and_skip_leaves_it_alone_out() {
        use std::os::unix::fs::PermissionsExt;
        let outside = [("d/a.txt", "a"), ("d/shut/x.txt", "x")];
        let (t, zip) = zip_of(&[("d/old.txt", "old"), ("d/shut/x.txt", "own")], &outside);
        let src = t.path().join("src");
        let pipe = crate::ops::at::c_path(&src.join("d/pipe")).expect("a path");
        // SAFETY: the name is NUL-terminated.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        let chmod = |path: &str, mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(src.join(path), mode).expect("chmod");
        };
        let adds = |name: &str| {
            let shown = Arc::new(archive::list(&zip, &meter()).expect("a listing"));
            let adds = vec![Adding {
                dir: src.clone(),
                names: vec![name.into()],
                under: PathBuf::new(),
                over: Over::Replaces,
            }];
            ArchiveJob::add_to_zip(zip.clone(), adds, shown, || {})
        };
        let before = (std::fs::read(&zip).expect("read"), stored(&zip));
        for (shut, mode) in [("d/shut/x.txt", 0o644), ("d/shut", 0o755)] {
            chmod(shut, 0);
            let cancelled = answered(adds("d"), Decision::Abort);
            assert!(
                matches!(
                    &cancelled[..],
                    [ArchiveEvent::Unread { text }, ArchiveEvent::Finished]
                        if text.contains(&format!("'{shut}'"))
                ),
                "{cancelled:?}"
            );
            assert_eq!(std::fs::read(&zip).expect("read"), before.0);

            let got = answered(adds("d"), Decision::Skip);
            let [
                ArchiveEvent::Unread { .. },
                ArchiveEvent::Left { left, .. },
                ArchiveEvent::Landed { .. },
                ArchiveEvent::Finished,
            ] = &got[..]
            else {
                panic!("asked once, told and landed, not {got:?}");
            };
            let mut named: Vec<&Path> = left.named.iter().map(|l| l.path.as_path()).collect();
            named.sort();
            assert_eq!(named, [Path::new("d/pipe"), Path::new(shut)]);
            let own = |all: &[(PathBuf, bool, u32, u64)]| {
                all.iter()
                    .find(|e| e.0 == Path::new("d/shut/x.txt"))
                    .cloned()
            };
            assert_eq!(
                own(&stored(&zip)),
                own(&before.1),
                "the zip's own file stays"
            );
            assert!(held(&zip).contains(&"d/a.txt".to_string()));

            let landed = std::fs::read(&zip).expect("read");
            let nothing = answered(adds(shut), Decision::Skip);
            assert!(
                matches!(
                    &nothing[..],
                    [ArchiveEvent::Unread { .. }, ArchiveEvent::Finished]
                ),
                "{nothing:?}"
            );
            assert_eq!(std::fs::read(&zip).expect("read"), landed);
            chmod(shut, mode);
            std::fs::write(&zip, &before.0).expect("write");
        }
    }

    #[test]
    fn a_passed_deadline_is_a_failure_with_its_own_box_and_a_cancel_says_nothing() {
        let zip = PathBuf::from("/d/a.zip");
        let late = ArchiveJob::rewriting("t", zip.clone(), || {}, |_, _| Err(Unwritten::TooLong));
        assert!(
            matches!(
                events(late).as_slice(),
                [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                    if text == "Cannot update a.zip: it took too long to rewrite."
            ),
            "a timeout gets a box"
        );
        let cancelled = ArchiveJob::rewriting("t", zip, || {}, |_, _| Err(Unwritten::Cancelled));
        assert!(matches!(
            events(cancelled).as_slice(),
            [ArchiveEvent::Finished]
        ));
    }

    #[test]
    fn a_second_rewrite_of_a_zip_waits_for_the_first_and_writes_on_what_it_left() {
        let (_t, zip) = zip_of(&[("a.txt", "a")], &[("b.txt", "b"), ("c.txt", "c")]);
        let (at_rename, renaming) = std::sync::mpsc::channel();
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let (seen_waiting, waiting) = std::sync::mpsc::channel();
        let gate = Mutex::new(gate);
        let _hook = hook(&zip, move |at| match at {
            Hook::Renaming => {
                let _ = at_rename.send(());
                let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(60));
            }
            Hook::Waiting => _ = seen_waiting.send(()),
        });
        let first = std::thread::spawn({
            let zip = zip.clone();
            move || paste(&zip, &["b.txt"])
        });
        renaming
            .recv_timeout(Duration::from_secs(60))
            .expect("the first reaches its rename");
        let second = std::thread::spawn({
            let zip = zip.clone();
            move || paste(&zip, &["c.txt"])
        });
        let waited = waiting.recv_timeout(Duration::from_secs(20));
        go.send(()).unwrap();
        // The second passes its rename too, once the first has put its zip in place.
        go.send(()).unwrap();
        let (first, second) = (first.join().unwrap(), second.join().unwrap());
        assert!(
            waited.is_ok(),
            "the second waits while the first holds the zip"
        );
        assert!(first.is_ok() && second.is_ok(), "{first:?} {second:?}");
        assert_eq!(held(&zip), ["a.txt", "b.txt", "c.txt"]);
    }

    #[test]
    fn a_file_system_that_refuses_the_lock_still_takes_the_rewrite() {
        for errno in [libc::ENOLCK, libc::EOPNOTSUPP, libc::EBADF, 524] {
            let (t, zip) = zip_of(&[("a.txt", "a")], &[("b.txt", "b")]);
            let keep = t.path().join("keep");
            std::fs::create_dir(&keep).expect("mkdir");
            let _refused = [t.path(), keep.as_path()].map(|dir| refuse(dir, Some(errno)));
            let out = paste(&zip, &["b.txt"]);
            assert!(out.is_ok(), "errno {errno}: {out:?}");
            let gone = kept(&zip, &["a.txt"], &keep);
            assert_eq!(held(&zip), ["b.txt"], "errno {errno}");
            put_back(&zip, &gone, &meter()).expect("Undo puts it back");
            assert_eq!(held(&zip), ["a.txt", "b.txt"], "errno {errno}");
        }
        let (t, zip) = zip_of(&[("a.txt", "a")], &[("b.txt", "b")]);
        let refused = refuse(t.path(), Some(libc::EIO));
        let out = paste(&zip, &["b.txt"]);
        drop(refused);
        assert!(out.is_err(), "another error fails the rewrite");
        assert_eq!(held(&zip), ["a.txt"]);
    }

    #[test]
    fn a_rewrite_on_a_share_that_keeps_no_modes_and_swaps_no_names_lands_like_a_save() {
        let share = |fails: &'static [(i32, bool)], gone_in_place: bool| {
            let (t, zip) = zip_of(&[("a.txt", "a")], &[("b.txt", "b")]);
            crate::ops::MODE_FAILS.set(Some(libc::EOPNOTSUPP));
            NO_SWAP.set(true);
            crate::ops::RENAME_FAILS.set(fails);
            crate::ops::REFILL_FAILS.set(gone_in_place);
            let out = paste(&zip, &["b.txt"]);
            crate::ops::MODE_FAILS.set(None);
            NO_SWAP.set(false);
            crate::ops::RENAME_FAILS.set(&[]);
            crate::ops::REFILL_FAILS.set(false);
            let temps = (std::fs::read_dir(zip.parent().unwrap()).unwrap())
                .map(|e| e.unwrap().path())
                .filter(|p| p.to_string_lossy().ends_with(TEMP_SUFFIX))
                .collect::<Vec<_>>();
            (t, zip, out.map(drop), temps)
        };
        let both = ["a.txt", "b.txt"];
        let (_t, zip, out, temps) = share(&[], false);
        assert_eq!((out, temps.len()), (Ok(()), 0));
        assert_eq!(held(&zip), both);

        let (_t, zip, out, temps) = share(&[(libc::EEXIST, false)], false);
        assert_eq!((out, temps.len()), (Ok(()), 0), "rewritten in place");
        assert_eq!(held(&zip), both);

        let (_t, zip, out, temps) = share(&[(libc::EIO, false)], false);
        assert!(out.is_err() && temps.is_empty(), "{out:?} {temps:?}");
        assert_eq!(held(&zip), ["a.txt"]);

        let lost = share(&[(libc::EIO, true), (libc::EIO, false)], false);
        let torn = share(&[(libc::EEXIST, false)], true);
        assert!(!lost.1.exists() && std::fs::read(&torn.1).unwrap().is_empty());
        for ((_t, zip, out, temps), kept) in [(lost, "a.zip"), (torn, "a (2).zip")] {
            let [temp] = &temps[..] else {
                panic!("{temps:?}");
            };
            let name = temp.file_name().unwrap().to_string_lossy();
            assert!(
                out.unwrap_err().contains(&*name),
                "the error names the only copy"
            );
            assert_eq!(held(temp), both);

            age(temp);
            sweep_beside(&zip);
            assert!(!temp.exists());
            assert_eq!(held(&zip.with_file_name(kept)), both);
        }
    }

    fn age(temp: &Path) {
        let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
        let f = std::fs::File::open(temp).unwrap();
        f.set_modified(hour_ago).unwrap();
    }

    /// The sweep of a write into another zip in the folder of `zip`.
    fn sweep_beside(zip: &Path) {
        let other = zip.with_file_name("other.zip");
        sweep_temps(zip.parent().unwrap(), &other, Duration::from_secs(60));
    }

    /// An idle temp file of a rewrite of `zip`, holding `bytes`.
    fn left_by_a_rewrite(zip: &Path, bytes: &[u8]) -> PathBuf {
        let (mut f, temp) = crate::ops::create_temp_ending(zip, None, TEMP_SUFFIX).unwrap();
        f.write_all(bytes).unwrap();
        age(&temp);
        temp
    }

    #[test]
    fn a_whole_zip_a_rewrite_left_gets_a_free_name_and_is_never_deleted() {
        use std::os::unix::fs::PermissionsExt;
        let (t, zip) = zip_of(&[("a.txt", "a")], &[("b.txt", "b")]);
        let old = std::fs::read(&zip).unwrap();
        paste(&zip, &["b.txt"]).unwrap();
        let newer = std::fs::read(&zip).unwrap();

        // The older copy put back under the zip's name, and a file under the next one.
        std::fs::write(&zip, &old).unwrap();
        std::fs::write(t.path().join("a (2).zip"), "other").unwrap();
        let temp = left_by_a_rewrite(&zip, &newer);
        sweep_beside(&zip);
        assert!(!temp.exists());
        let bytes = |name: &str| std::fs::read(t.path().join(name)).unwrap();
        assert_eq!(bytes("a.zip"), old);
        assert_eq!(bytes("a (2).zip"), b"other");
        assert_eq!(bytes("a (3).zip"), newer);

        let temp = left_by_a_rewrite(&zip, &newer);
        std::fs::set_permissions(t.path(), Permissions::from_mode(0o555)).unwrap();
        sweep_beside(&zip);
        std::fs::set_permissions(t.path(), Permissions::from_mode(0o755)).unwrap();
        assert!(temp.exists(), "it stays where the rename fails");

        let long = zip.with_file_name("z".repeat(236) + ".zip");
        std::fs::rename(&zip, &long).unwrap();
        let temp = left_by_a_rewrite(&long, &newer);
        sweep_temps(t.path(), &long, Duration::from_secs(60));
        assert!(!temp.exists());
        assert_eq!(bytes(&("z".repeat(236) + " (2).zip")), newer);
    }

    #[test]
    fn a_password_zip_a_rewrite_left_keeps_its_password() {
        let (_t, zip) = zip_of(&[("a.txt", "a")], &[]);
        let lock = ["--options", "zip:encryption=aes256", "--passphrase", "pw"];
        by_hand(&zip, &lock);
        let locked = std::fs::read(&zip).unwrap();
        left_by_a_rewrite(&zip, &locked);
        sweep_beside(&zip);
        let kept = zip.with_file_name("a (2).zip");
        assert!(archive::zip_sealed(&kept));
        assert_eq!(std::fs::read(kept).unwrap(), locked);
    }

    #[test]
    fn a_half_zip_a_rewrite_left_is_removed_though_its_zip_is_gone() {
        let (t, zip) = zip_of(&[("a.txt", "a")], &[]);
        let _as_on_nfs = refuse(t.path(), None);
        let whole = std::fs::read(&zip).unwrap();
        for gone in [false, true] {
            if gone {
                std::fs::rename(&zip, zip.with_file_name("renamed.zip")).unwrap();
            }
            let half = left_by_a_rewrite(&zip, &whole[..whole.len() - 1]);
            sweep_beside(&zip);
            assert!(!half.exists());
        }
        assert!(!zip.exists() && !t.path().join("a (2).zip").exists());
    }

    #[test]
    fn a_wait_on_a_held_lock_is_no_stall() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let (t, zip) = zip_of(&[("a.txt", "a")], &[]);
        let m = meter();
        let ended = Arc::new(AtomicBool::new(false));
        let (gave_up, given) = std::sync::mpsc::channel();
        let (clock, deadline) = (crate::progress::Clock::held(), Duration::from_millis(100));
        crate::progress::watch(&m, &ended, deadline, clock.clone(), "lockwait", move |_| {
            let _ = gave_up.send(());
        });
        // Each refused try moves the watch's clock a quarter deadline on.
        let tries = Arc::new(AtomicUsize::new(0));
        let _hook = hook(&zip, {
            let tries = tries.clone();
            move |at| {
                if matches!(at, Hook::Waiting) {
                    clock.advance(deadline / 4);
                    tries.fetch_add(1, Ordering::SeqCst);
                }
            }
        });
        let refused = refuse(t.path(), Some(libc::EWOULDBLOCK));
        let waiter = std::thread::spawn({
            let (zip, m) = (zip.clone(), m.clone());
            move || {
                let lock = std::fs::File::open(&zip).unwrap();
                take_lock(lock, &zip, &m).map(|_| true)
            }
        });
        let until = Instant::now() + Duration::from_secs(30);
        while tries.load(Ordering::SeqCst) < 24 {
            assert!(
                Instant::now() < until,
                "the wait goes on past six deadlines"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(refused);
        let got = waiter.join().unwrap();
        ended.store(true, Ordering::Release);
        assert_eq!(got, Ok(true), "the lock is taken once it is free");
        assert!(given.try_recv().is_err(), "no give-up over six deadlines");
        assert_eq!(m.phase(), Phase::Preparing);
    }

    /// A watch of `m` on `clock` with `deadline`, whether it gave up, and the job's end to set.
    fn watched(
        m: &Arc<Meter>,
        deadline: Duration,
        clock: &crate::progress::Clock,
    ) -> (
        std::sync::mpsc::Receiver<()>,
        Arc<std::sync::atomic::AtomicBool>,
    ) {
        let ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (gave_up, given) = std::sync::mpsc::channel();
        crate::progress::watch(m, &ended, deadline, clock.clone(), "packing", move |_| {
            let _ = gave_up.send(());
        });
        (given, ended)
    }

    #[test]
    fn an_undo_that_packs_a_large_entry_again_is_no_stall() {
        use std::io::Read;
        let (t, zip) = zip_of(&[("a.txt", "a")], &[("b.txt", "b")]);
        let big = t.path().join("made/big");
        let noise = std::fs::File::open("/dev/urandom").unwrap();
        std::io::copy(
            &mut noise.take(32 << 20),
            &mut std::fs::File::create(&big).unwrap(),
        )
        .unwrap();
        by_hand(
            &zip,
            &["-C", t.path().join("made").to_str().unwrap(), "big"],
        );
        let added = pasted(&zip, &["b.txt"]);

        let (m, clock) = (meter(), crate::progress::Clock::held());
        let deadline = Duration::from_millis(100);
        let (given, ended) = watched(&m, deadline, &clock);
        // Only a look that saw the child read moves the clock, so a starved child is no stall.
        let looks = std::rc::Rc::new(std::cell::RefCell::new(HashSet::new()));
        crate::extract::tests::LOOKED.set(Some(Box::new({
            let (looks, m) = (looks.clone(), m.clone());
            move |more| {
                if more {
                    looks.borrow_mut().insert(m.snapshot().bytes);
                    clock.advance(deadline / 3);
                }
            }
        })));
        let out = take_out(&zip, &added, &m);
        crate::extract::tests::LOOKED.set(None);
        ended.store(true, std::sync::atomic::Ordering::Release);
        assert!(out.is_ok(), "{:?}", out.err().map(|e| e.why()));
        assert!(given.try_recv().is_err(), "no give-up while it packs");
        assert!(
            looks.borrow().len() > 3,
            "the bar moves with the data past the deadline: {looks:?}"
        );
        assert_eq!(m.snapshot().bytes, m.snapshot().total_bytes);
        assert_eq!(held(&zip), ["a.txt", "big"]);
    }

    #[test]
    fn a_packing_child_that_reads_nothing_is_given_up_on() {
        let (_t, zip) = zip_of(&[("a.txt", "a")], &[]);
        let (m, clock) = (meter(), crate::progress::Clock::held());
        let deadline = Duration::from_millis(100);
        let (given, _ended) = watched(&m, deadline, &clock);
        crate::extract::tests::LOOKED.set(Some(Box::new(move |_| clock.advance(deadline / 3))));
        let out = tempfile::tempfile().unwrap();
        let got = run(
            &[["sleep", "60"].map(OsString::from).to_vec()],
            (std::fs::File::open(&zip).unwrap(), out),
            (&[], &[]),
            (60, 1 << 20),
            Written {
                from: 0,
                total: Totals::default(),
                packed: false,
            },
            &m,
        );
        crate::extract::tests::LOOKED.set(None);
        assert_eq!(got, Err(Failure::Cancelled.why()));
        assert!(given.try_recv().is_ok(), "the watch gave up");
    }

    #[test]
    fn a_chain_gives_the_error_that_ended_it() {
        for (first, last, why) in [
            ("Write error", "Disk on fire", "Disk on fire"),
            ("ZIP bad CRC", "Truncated tar archive", "ZIP bad CRC"),
            ("ZIP bad CRC", "", "ZIP bad CRC"),
        ] {
            let child = |said: &str| {
                let fails = format!("cat; echo 'bsdtar: {said}' >&2; exit 1");
                let runs = if said.is_empty() { "cat" } else { &fails };
                ["sh", "-c", runs].map(OsString::from).to_vec()
            };
            let got = run(
                &[child(first), child(last)],
                (
                    std::fs::File::open("/dev/null").unwrap(),
                    tempfile::tempfile().unwrap(),
                ),
                (&[], &[]),
                (60, 1 << 20),
                Written {
                    from: 0,
                    total: Totals::default(),
                    packed: false,
                },
                &meter(),
            );
            assert_eq!(got, Err(why.to_string()), "{first}, {last}");
        }
    }

    #[test]
    fn a_zip_in_a_folder_that_takes_no_file_says_so_in_words() {
        use std::os::unix::fs::PermissionsExt;
        let (t, zip) = zip_of(&[("a.txt", "a")], &[("b.txt", "b")]);
        let mode = |mode| {
            std::fs::set_permissions(t.path(), Permissions::from_mode(mode)).expect("chmod");
        };
        mode(0o500);
        let refused = paste(&zip, &["b.txt"]);
        mode(0o700);
        assert_eq!(refused.err().as_deref(), Some("Access is denied."));
    }

    #[test]
    fn an_undo_past_the_rewrites_deadline_says_so_and_keeps_its_entry() {
        use crate::removal::{Removal, RemoveEvent, RemoveJob};
        for deleted in [false, true] {
            let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[("c.txt", "c")]);
            let undo = crate::undo::SharedUndo::at(t.path().join("reprise-undo"));
            let mut why = tr!("archive-update-too-long");
            if deleted {
                delete_kept(&zip, "a.txt", &undo);
                let copy = top_copy(&undo);
                why = tr!(
                    "archive-undo-kept",
                    why = why,
                    copy = copy.display().to_string()
                );
            } else {
                let (wrote, rewrote) = pasting(&zip, &["c.txt"]).unwrap();
                let Wrote::Added(added) = wrote else {
                    panic!("an undo entry, not {wrote:?}");
                };
                undo.push(crate::undo::Undoable::InZip {
                    zip: zip.clone(),
                    rewrote,
                    wrote: ZipUndo::Added { added, made: false },
                });
            }
            let (label, before) = (undo.label(), std::fs::read(&zip).unwrap());
            let (u, running) = undo.take().expect("an entry to undo");
            let steps = u.run(false).into_iter();
            DEADLINES.lock().unwrap().push((zip.clone(), 0));
            let meter: Arc<std::sync::OnceLock<Arc<Meter>>> = Arc::default();
            // Only the deadline cancels the job.
            let _hook = hook(&zip, {
                let meter = meter.clone();
                move |_| {
                    while !meter.wait().cancelled() {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            });
            let mut job = RemoveJob::start(
                steps.map(|s| Removal::Undo(Box::new(s))).collect(),
                None,
                || {},
            );
            meter.set(job.meter().clone()).unwrap();
            let until = Instant::now() + Duration::from_secs(30);
            let mut got = Vec::new();
            while !job.is_finished() {
                assert!(Instant::now() < until, "the job ends");
                got.extend(job.poll());
                std::thread::sleep(Duration::from_millis(5));
            }
            DEADLINES.lock().unwrap().retain(|(z, _)| *z != zip);
            let [
                RemoveEvent::Failed { index: 0, error },
                RemoveEvent::Finished,
            ] = &got[..]
            else {
                panic!("a failure and the end, not {got:?}");
            };
            assert_eq!(reprisekit::ioerr::why(error), why);
            let left = undo.put_back(u, running, 0, Some(error), Default::default());
            assert!(
                left.is_some() && undo.label() == label,
                "it can be tried again"
            );
            assert_eq!(std::fs::read(&zip).unwrap(), before);
        }
    }

    #[test]
    fn a_save_that_waited_on_another_rewrite_is_refused_and_the_other_kept() {
        let (_t, zip) = zip_of(&[("a.txt", "a")], &[("b.txt", "b")]);
        let (at_rename, renaming) = std::sync::mpsc::channel();
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let (seen_waiting, waiting) = std::sync::mpsc::channel();
        let gate = Mutex::new(gate);
        let _hook = hook(&zip, move |at| match at {
            Hook::Renaming => {
                let _ = at_rename.send(());
                let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(60));
            }
            Hook::Waiting => _ = seen_waiting.send(()),
        });
        let first = std::thread::spawn({
            let zip = zip.clone();
            move || paste(&zip, &["b.txt"])
        });
        renaming
            .recv_timeout(Duration::from_secs(60))
            .expect("the paste reaches its rename");
        let m = meter();
        let save = std::thread::spawn({
            let (zip, m) = (zip.clone(), m.clone());
            move || update(&zip, Path::new("a.txt"), b"saved", &m).map_err(|e| e.why())
        });
        let waited = waiting.recv_timeout(Duration::from_secs(20));
        assert_eq!(m.phase(), Phase::Waiting, "the save says it waits");
        go.send(()).unwrap();
        let (first, save) = (first.join().unwrap(), save.join().unwrap());
        assert!(waited.is_ok() && first.is_ok(), "{first:?}");
        assert_eq!(save, Err(tr!("archive-update-changed")));
        assert_eq!(held(&zip), ["a.txt", "b.txt"]);
    }

    #[test]
    fn a_file_that_cannot_swap_back_is_kept_under_a_free_name_the_sweep_leaves() {
        let t = tempfile::tempdir().unwrap();
        let zip = t.path().join("a.zip");
        std::fs::write(&zip, "ours").unwrap();
        let tmp = t.path().join(".a.zip.0123456789abcdef.zipwrite");
        std::fs::write(&tmp, "theirs").unwrap();
        let why = kept_apart(Temp(tmp.clone()), &zip);
        assert!(why.ends_with("was kept as a (2).zip."), "{why}");
        assert_eq!(
            std::fs::read(t.path().join("a (2).zip")).unwrap(),
            b"theirs"
        );
        assert!(!tmp.exists());
        assert_eq!(temp_of("a (2).zip"), None);
    }

    #[test]
    fn a_zip_with_a_240_byte_name_takes_a_paste_and_a_temp_left_beside_it_is_swept() {
        let (_t, zip) = zip_of(&[("a.txt", "a")], &[("b.txt", "b")]);
        let long = zip.with_file_name("z".repeat(236) + ".zip");
        std::fs::rename(&zip, &long).unwrap();
        paste(&long, &["b.txt"]).unwrap();
        assert_eq!(held(&long), ["a.txt", "b.txt"]);
        let (f, left) = crate::ops::create_temp_ending(&long, None, TEMP_SUFFIX).unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .unwrap();
        drop(f);
        sweep_temps(long.parent().unwrap(), &long, Duration::from_secs(1));
        assert!(!left.exists(), "{}", left.display());
        assert_eq!(held(&long), ["a.txt", "b.txt"]);
    }

    #[test]
    fn a_name_taken_after_its_check_is_never_renamed_over() {
        let t = tempfile::tempdir().unwrap();
        let tmp = t.path().join(".a.zip.0123456789abcdef.zipwrite");
        std::fs::write(&tmp, "theirs").unwrap();
        std::fs::write(t.path().join("a (2).zip"), "other").unwrap();
        let free = rename_free(&tmp, (t.path(), OsStr::new("a.zip")), |n| n == "a.zip");
        assert_eq!(free.unwrap(), "a (3).zip");
        assert_eq!(std::fs::read(t.path().join("a (2).zip")).unwrap(), b"other");
        assert_eq!(
            std::fs::read(t.path().join("a (3).zip")).unwrap(),
            b"theirs"
        );
    }

    #[test]
    fn a_zip_replaced_between_the_check_and_the_rename_is_kept_and_the_rewrite_refused() {
        let (_t, zip) = zip_of(&[("a.txt", "a")], &[("b.txt", "b")]);
        let other = zip.with_file_name("other.zip");
        std::fs::copy(&zip, &other).unwrap();
        by_hand(
            &other,
            &["-C", zip.with_file_name("src").to_str().unwrap(), "b.txt"],
        );
        let theirs = std::fs::read(&other).unwrap();
        let _hook = hook(&zip, {
            let (zip, other) = (zip.clone(), other.clone());
            move |at| {
                if at == Hook::Renaming {
                    std::fs::rename(&other, &zip).unwrap();
                }
            }
        });
        let out = paste(&zip, &["b.txt"]);
        assert_eq!(out.err(), Some(tr!("archive-update-changed")));
        assert_eq!(
            std::fs::read(&zip).unwrap(),
            theirs,
            "the zip put there stays"
        );
        let left: Vec<_> = std::fs::read_dir(zip.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(TEMP_SUFFIX))
            .collect();
        assert!(left.is_empty(), "no temp file is left: {left:?}");
    }

    /// Every entry `zip` holds by its central directory: path, folder, CRC-32 and size.
    fn stored(zip: &Path) -> Vec<(PathBuf, bool, u32, u64)> {
        let mut all: Vec<_> = (archive::zip_stored(zip)
            .expect("a central directory")
            .iter())
        .map(|s| (s.path.clone(), s.folder, s.crc, s.size))
        .collect();
        all.sort();
        all
    }

    /// Every entry `zip` lists, by path, with its mode.
    fn modes(zip: &Path) -> Vec<(PathBuf, u32)> {
        let mut all: Vec<_> = (archive::list_keyed(zip, None, &meter()).expect("a listing"))
            .iter()
            .map(|e| (e.path.clone(), e.mode))
            .collect();
        all.sort();
        all
    }

    /// Deletes `roots` from `zip`, keeping the copy for Undo in `keep`.
    fn deleted(zip: &Path, roots: &[&str], keep: &Path) -> Result<Wrote, String> {
        let roots: Vec<PathBuf> = roots.iter().map(PathBuf::from).collect();
        let wrote = delete(zip, &roots, Some(keep), &meter());
        wrote.map(|(wrote, _)| wrote).map_err(|e| e.why())
    }

    fn kept(zip: &Path, roots: &[&str], keep: &Path) -> Kept {
        match deleted(zip, roots, keep) {
            Ok(Wrote::Deleted(kept, file)) => {
                file.keep();
                kept
            }
            other => panic!("an undo entry, not {other:?}"),
        }
    }

    fn renamed(zip: &Path, from: &str, name: &str) -> Result<Wrote, String> {
        let wrote = rename(zip, Path::new(from), OsStr::new(name), &meter());
        wrote.map(|(wrote, _)| wrote).map_err(|e| e.why())
    }

    const ODD: &str = "a.b*[x]$^&~|,1";

    #[test]
    fn undo_of_a_delete_puts_back_each_entry_with_its_crc_and_mode() {
        let (t, zip) = zip_of(
            &[
                ("docs/a.txt", "a"),
                ("docs/sub/b.txt", "bb"),
                ("docs2/c.txt", "c"),
                (&format!("{ODD}/d.txt"), "d"),
                ("top.txt", "top"),
            ],
            &[],
        );
        by_hand(&zip, &["--options", "zip:compression=store"]);
        let keep = t.path().join("keep");
        let before = (stored(&zip), modes(&zip));
        let gone = kept(&zip, &["docs", ODD], &keep);
        assert_eq!(held(&zip), ["docs2/c.txt", "top.txt"]);
        assert_eq!(
            gone.entries.roots,
            [PathBuf::from(ODD), PathBuf::from("docs")]
        );
        assert!(gone.copy.starts_with(&keep), "the copy is in its folder");
        put_back(&zip, &gone, &meter()).expect("Undo puts them back");
        assert_eq!((stored(&zip), modes(&zip)), before);
        assert!(
            !gone.copy.exists(),
            "the copy goes once its entries are back"
        );
    }

    #[test]
    fn undo_of_a_delete_of_everything_writes_the_copy_alone() {
        let (t, zip) = zip_of(&[("a.txt", "a")], &[]);
        let before = stored(&zip);
        let gone = kept(&zip, &["a.txt"], &t.path().join("keep"));
        assert_eq!(std::fs::read(&zip).expect("read"), EMPTY_ZIP);
        put_back(&zip, &gone, &meter()).expect("Undo puts it back");
        assert_eq!(stored(&zip), before);
    }

    #[test]
    fn undo_of_a_delete_refuses_a_name_taken_since_or_a_copy_changed() {
        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[("a.txt", "new")]);
        let keep = t.path().join("keep");
        let mut gone = kept(&zip, &["a.txt"], &keep);
        let (_, rewrote) = pasting(&zip, &["a.txt"]).expect("a new a.txt");
        // As the paste's history entry would explain the zip it left.
        gone.zip = rewrote.left;
        let before = std::fs::read(&zip).expect("read");
        let refused = put_back(&zip, &gone, &meter()).expect_err("a.txt is taken");
        assert_eq!(
            refused.why(),
            "'a.txt' cannot go back: an item of that name is there now."
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before);
        assert!(gone.copy.exists(), "a refused Undo keeps the copy");

        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[]);
        let gone = kept(&zip, &["a.txt"], &t.path().join("keep"));
        by_hand(
            &gone.copy,
            &[
                "-C",
                t.path().join("made").to_str().expect("utf-8"),
                "b.txt",
            ],
        );
        let before = std::fs::read(&zip).expect("read");
        let refused = put_back(&zip, &gone, &meter()).expect_err("the copy holds more");
        assert_eq!(
            refused.why(),
            "the copy of 'a.txt' kept for Undo is gone or has changed."
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before);
    }

    #[test]
    fn a_delete_refuses_what_would_stay_or_go_unseen() {
        let links =
            "'d' holds links or special files, which a compressed folder leaves as they are.";
        let named = "it has other links to it, which would keep what is deleted.";
        let outside =
            "it holds entries whose names lead outside its folder, so it was left as it was.";
        for (entry, other_name, why) in [
            (("d/l", "-> x.txt"), false, links),
            (("a.txt", "a"), true, named),
            (("d/../a.txt", "a"), false, outside),
        ] {
            let (t, zip) = zip_of(&[("d/x.txt", "x"), entry], &[]);
            if other_name {
                std::fs::hard_link(&zip, t.path().join("b.zip")).expect("a hard link");
            }
            let keep = t.path().join("keep");
            let before = std::fs::read(&zip).expect("read");
            assert_eq!(deleted(&zip, &["d"], &keep).err().as_deref(), Some(why));
            let for_good = delete(&zip, &["d".into()], None, &meter());
            assert_eq!(for_good.err().map(|e| e.why()).as_deref(), Some(why));
            assert_eq!(std::fs::read(&zip).expect("read"), before);
            assert!(!keep.exists());
        }
    }

    #[test]
    fn a_delete_past_what_undo_keeps_deletes_nothing_unless_asked_for_good() {
        let files: Vec<(String, String)> = (0..=MOST_ROOTS)
            .map(|i| (format!("{i}"), "x".into()))
            .collect();
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_str()))
            .collect();
        let (t, zip) = zip_of(&files, &[]);
        let before = std::fs::read(&zip).expect("read");
        let many: Vec<PathBuf> = files.iter().map(|(n, _)| PathBuf::from(n)).collect();
        let keep = t.path().join("keep");
        assert_eq!(
            delete(&zip, &many, Some(&keep), &meter()).err(),
            Some(Unwritten::Unkept(NoUndo::Many))
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before);
        let wrote = delete(&zip, &many[1..], None, &meter());
        assert!(matches!(wrote, Ok((Wrote::Unrecorded, _))), "{wrote:?}");
        assert_eq!(held(&zip), ["0"]);
        let entry = |size| Entry {
            path: "a.txt".into(),
            kind: Kind::File,
            size,
            modified: None,
            mode: 0o644,
            crc: None,
        };
        let roots = [PathBuf::from("a.txt")];
        assert_eq!(
            delete_undo(&[entry(KEPT_MOST + 1)], &roots),
            Err(NoUndo::Large)
        );
        assert_eq!(delete_undo(&[entry(KEPT_MOST)], &roots), Ok(()));
    }

    #[test]
    fn a_delete_whose_copy_cannot_be_made_deletes_nothing_and_says_why() {
        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[]);
        let before = std::fs::read(&zip).expect("read");
        let keep = t.path().join("keep");
        std::fs::write(&keep, "a file where the folder goes").expect("write");
        let refused = delete(&zip, &[PathBuf::from("a.txt")], Some(&keep), &meter());
        assert!(
            matches!(&refused, Err(Unwritten::Unkept(NoUndo::Unkept(_)))),
            "{refused:?}"
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before);
    }

    #[test]
    fn a_delete_job_pushes_the_entry_owning_its_copy_or_asks_again_without_a_folder() {
        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[]);
        let undo = crate::undo::SharedUndo::at(t.path().join("reprise-undo"));
        let roots = vec![PathBuf::from("a.txt")];
        let job =
            ArchiveJob::delete_in_zip(zip.clone(), roots.clone(), Keep::Copy(undo.clone()), || {});
        let got = events(job);
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Landed {
                        undo: ForUndo::Nothing,
                        ..
                    },
                    ArchiveEvent::Finished
                ]
            ),
            "{got:?}"
        );
        let copy = undo.top(|_, u| match u {
            crate::undo::Undoable::InZip {
                wrote: ZipUndo::Deleted(kept),
                ..
            } => kept.copy.clone(),
            u => panic!("a Delete in a zip: {u:?}"),
        });
        let copy = copy.expect("the job pushed its entry");
        assert_eq!(copy.parent(), undo.kept_dir().as_deref());
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode() & 0o777;
        assert_eq!(
            (mode(copy.parent().expect("its folder")), mode(&copy)),
            (0o700, 0o600)
        );

        let own = crate::undo::SharedUndo::default();
        let job =
            ArchiveJob::delete_in_zip(zip.clone(), vec!["b.txt".into()], Keep::Copy(own), || {});
        let got = events(job);
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Unkept {
                        no_undo: NoUndo::Unkept(_)
                    },
                    ArchiveEvent::Finished
                ]
            ),
            "{got:?}"
        );
        assert_eq!(held(&zip), ["b.txt"], "nothing more was deleted");
    }

    #[test]
    fn a_zip_with_names_in_an_old_code_page_takes_every_change_and_keeps_them() {
        let (t, zip) = zip_of(
            &[("a.txt", "a"), ("cafX.txt", "b"), ("d/cafX.txt", "c")],
            &[("new.txt", "new")],
        );
        // As older tools write them: not UTF-8, and not flagged as it.
        let mut bytes = std::fs::read(&zip).expect("read");
        while let Some(at) = bytes.windows(4).position(|w| w == b"cafX") {
            bytes[at + 3] = 0x82;
        }
        std::fs::write(&zip, bytes).expect("write");
        let raw = |name: &[u8]| PathBuf::from(OsStr::from_bytes(name));
        let bad = raw(b"caf\x82.txt");
        let names = || -> Vec<PathBuf> { stored(&zip).into_iter().map(|e| e.0).collect() };
        let whole = [raw(b"a.txt"), bad.clone(), raw(b"d/caf\x82.txt")];
        assert_eq!(names(), whole);

        let added = pasted(&zip, &["new.txt"]);
        undo(&zip, &added).expect("Undo takes it out");
        assert_eq!(names(), whole);

        let gone = {
            let keep = t.path().join("keep");
            let roots = [bad.clone()];
            match delete(&zip, &roots, Some(&keep), &meter())
                .expect("deleted")
                .0
            {
                Wrote::Deleted(kept, file) => {
                    file.keep();
                    kept
                }
                other => panic!("an undo entry, not {other:?}"),
            }
        };
        assert_eq!(names(), [&whole[0], &whole[2]].map(Clone::clone));
        put_back(&zip, &gone, &meter()).expect("Undo puts it back");
        assert_eq!(names(), whole);

        rename(&zip, &bad, OsStr::new("b.txt"), &meter()).expect("renamed");
        renamed(&zip, "d", "e").expect("renamed");
        assert_eq!(
            names(),
            [raw(b"a.txt"), raw(b"b.txt"), raw(b"e/caf\x82.txt")]
        );

        let key = Key::new(zeroize::Zeroizing::new("pw".into())).expect("a key");
        rekeyed(&zip, &Password::Add(key.clone()), &meter()).expect("a password");
        assert!(archive::zip_sealed(&zip));
        rekeyed(&zip, &Password::Remove(key), &meter()).expect("no password");
        assert_eq!(names()[2], raw(b"e/caf\x82.txt"));
    }

    #[test]
    fn a_deleted_folder_is_one_pattern_and_folders_pasted_together_one_stage() {
        let names: Vec<String> = (0..1000).map(|i| format!("folder/f{i}")).collect();
        let mut files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "x")).collect();
        // A name the stage that adds gives its own folder.
        let own = ["folder2/x", "q/folder/x", "reprise-adding-0/0/0/x"];
        files.extend(own.map(|n| (n, "own")));
        let outside: Vec<String> = (0..50).map(|i| format!("{i}/n{i}")).collect();
        let outside: Vec<(&str, &str)> = outside.iter().map(|n| (n.as_str(), "new")).collect();
        let (t, zip) = zip_of(&files, &outside);
        let gone = kept(&zip, &["folder"], &t.path().join("keep"));
        assert_eq!(
            (held(&zip), RAN.take()),
            (own.map(String::from).into(), vec![1, 0])
        );
        put_back(&zip, &gone, &meter()).expect("Undo puts them back");
        assert_eq!(held(&zip).len(), 1003);

        let adds: Vec<Adding> = (0..50)
            .map(|i| Adding {
                dir: t.path().join("src").join(i.to_string()),
                names: vec![format!("n{i}").into()],
                under: if i % 2 == 0 {
                    ODD.into()
                } else {
                    PathBuf::new()
                },
                over: if i % 3 == 0 {
                    Over::Keeps
                } else {
                    Over::Replaces
                },
            })
            .collect();
        rewrite(&zip, &adds, &meter(), Bound::default()).expect("written");
        assert_eq!(RAN.take().len(), 2);
        let held = held(&zip);
        assert_eq!(held.len(), 1003 + 50);
        for name in own
            .map(String::from)
            .into_iter()
            .chain([format!("{ODD}/n48"), "n49".into()])
        {
            assert!(held.contains(&name), "{name}");
        }
    }

    #[test]
    fn a_delete_or_rename_in_a_password_protected_zip_is_refused() {
        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[]);
        let lock = ["--options", "zip:encryption=zipcrypt", "--passphrase", "pw"];
        by_hand(&zip, &lock);
        let before = std::fs::read(&zip).expect("read");
        let locked = Some("it is password-protected.");
        let keep = t.path().join("keep");
        assert_eq!(deleted(&zip, &["a.txt"], &keep).err().as_deref(), locked);
        assert_eq!(renamed(&zip, "a.txt", "c.txt").err().as_deref(), locked);
        assert_eq!(std::fs::read(&zip).expect("read"), before);
    }

    #[test]
    fn delete_rename_and_their_undo_keep_a_zips_dot_slash_names() {
        let (t, zip) = zip_of(
            &[
                ("docs/a.txt", "a"),
                ("docs/sub/b.txt", "bb"),
                ("top.txt", "top"),
            ],
            &[],
        );
        let status = std::process::Command::new("bsdtar")
            .args(["-c", "--format", "zip", "-f"])
            .arg(&zip)
            .arg("-C")
            .arg(t.path().join("made"))
            .arg(".")
            .status()
            .expect("bsdtar runs");
        assert!(status.success());
        let before = (stored(&zip), modes(&zip));
        let gone = kept(&zip, &["docs"], &t.path().join("keep"));
        assert_eq!(held(&zip), ["top.txt"]);
        put_back(&zip, &gone, &meter()).expect("Undo puts them back");
        assert_eq!((stored(&zip), modes(&zip)), before);

        let Ok(Wrote::Renamed { from, now }) = renamed(&zip, "docs", "papers") else {
            panic!("a rename with an undo entry");
        };
        assert_eq!(
            held(&zip),
            [
                "papers",
                "papers/a.txt",
                "papers/sub",
                "papers/sub/b.txt",
                "top.txt"
            ]
        );
        rename_back(&zip, &from, &now, &meter()).expect("Undo renames it back");
        assert_eq!((stored(&zip), modes(&zip)), before);
    }

    #[test]
    fn undo_of_a_delete_refuses_another_zip_put_in_its_place() {
        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[]);
        let gone = kept(&zip, &["a.txt"], &t.path().join("keep"));
        let other = t.path().join("other.zip");
        std::fs::copy(&zip, &other).expect("copy");
        std::fs::rename(&other, &zip).expect("rename");
        let before = std::fs::read(&zip).expect("read");
        let refused = put_back(&zip, &gone, &meter()).expect_err("another file");
        assert_eq!(
            refused.why(),
            "it is not the compressed folder 'a.txt' was deleted from: another file took its place since."
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before);
    }

    /// Deletes `root` from `zip` on a job keeping its copy for `undo`, which takes its entry.
    fn delete_kept(zip: &Path, root: &str, undo: &crate::undo::SharedUndo) {
        let keep = Keep::Copy(undo.clone());
        let got = events(ArchiveJob::delete_in_zip(
            zip.to_path_buf(),
            vec![root.into()],
            keep,
            || {},
        ));
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Landed {
                        undo: ForUndo::Nothing,
                        ..
                    },
                    ArchiveEvent::Finished
                ]
            ),
            "{got:?}"
        );
    }

    /// The copy the Delete on top of `undo` keeps.
    fn top_copy(undo: &crate::undo::SharedUndo) -> PathBuf {
        let copy = undo.top(|_, u| match u {
            crate::undo::Undoable::InZip {
                wrote: ZipUndo::Deleted(kept),
                ..
            } => kept.copy.clone(),
            u => panic!("a Delete in a zip: {u:?}"),
        });
        copy.expect("an entry")
    }

    /// Undo on `undo`'s top entry, as a removal job runs it.
    fn undo_top(undo: &crate::undo::SharedUndo) -> std::io::Result<()> {
        let (u, running) = undo.take().expect("an entry to undo");
        let (done, error, reversed) = u.reverse(None, false);
        undo.put_back(u, running, done, error.as_ref(), reversed);
        error.map_or(Ok(()), Err)
    }

    /// The copies left in `undo`'s folder.
    fn copies_in(undo: &crate::undo::SharedUndo) -> usize {
        let dir = undo.kept_dir().expect("a folder");
        (std::fs::read_dir(dir).expect("the folder").flatten())
            .filter(|k| is_copy_name(&k.file_name()))
            .count()
    }

    #[test]
    fn a_delete_the_history_takes_no_entry_for_sets_its_copy_beside_the_zip_and_says_so() {
        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[]);
        let file = t.path().join("reprise-undo");
        let undo = crate::undo::SharedUndo::at(file).retrying_for(Duration::from_millis(300));
        let lock = std::fs::File::create(t.path().join("reprise-undo.lock")).expect("the lock");
        let lock = Locked::try_new(lock, libc::LOCK_EX).expect("the lock is free");
        let keep = Keep::Copy(undo.clone());
        let job = ArchiveJob::delete_in_zip(zip.clone(), vec!["a.txt".into()], keep, || {});
        let got = events(job);
        let out = t.path().join("a deleted items.zip");
        let said = format!(
            "Undo could not record this Delete, so what was deleted is in {}.",
            out.display()
        );
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Landed {
                        undo: ForUndo::Barrier,
                        ..
                    },
                    ArchiveEvent::Failed { text, .. },
                    ArchiveEvent::Finished
                ] if *text == said
            ),
            "{got:?}"
        );
        assert_eq!(held(&zip), ["b.txt"]);
        assert_eq!(held(&out), ["a.txt"], "the copy holds what was deleted");
        assert_eq!(copies_in(&undo), 0);

        let undo = undo.retrying_for(Duration::from_secs(5));
        let keep = Keep::Copy(undo.clone());
        let job = ArchiveJob::delete_in_zip(zip.clone(), vec!["b.txt".into()], keep, || {});
        let until = Instant::now() + Duration::from_secs(5);
        while job.meter().phase() != Phase::Waiting {
            assert!(
                Instant::now() < until,
                "the job says it waits for the history"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(lock);
        let got = events(job);
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Landed {
                        undo: ForUndo::Nothing,
                        ..
                    },
                    ArchiveEvent::Finished
                ]
            ),
            "{got:?}"
        );
        assert_eq!(
            undo.label(),
            Some(crate::undo::Label::Delete),
            "a retried push lands"
        );
    }

    #[test]
    fn undo_delete_puts_back_into_the_zip_a_save_wrote_since() {
        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[]);
        let undo = crate::undo::SharedUndo::at(t.path().join("reprise-undo"));
        delete_kept(&zip, "a.txt", &undo);
        let save = ArchiveJob::update_entry(
            zip.clone(),
            "b.txt".into(),
            b"bb".to_vec(),
            None,
            undo.clone(),
            || {},
        );
        let got = events(save);
        assert!(
            matches!(
                &got[..],
                [ArchiveEvent::Landed { .. }, ArchiveEvent::Finished]
            ),
            "{got:?}"
        );
        undo_top(&undo).expect("Undo puts a.txt back into the saved zip");
        assert_eq!(held(&zip), ["a.txt", "b.txt"]);
    }

    #[test]
    fn undo_delete_sets_its_copy_out_of_another_zip_put_in_its_place_though_a_save_wrote_it() {
        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[]);
        let undo = crate::undo::SharedUndo::at(t.path().join("reprise-undo"));
        delete_kept(&zip, "a.txt", &undo);
        let copy = top_copy(&undo);
        let (_other_dir, other) = zip_of(&[("c.txt", "c")], &[]);
        std::fs::rename(&other, &zip).expect("another zip takes its place");
        let save = ArchiveJob::update_entry(
            zip.clone(),
            "c.txt".into(),
            b"cc".to_vec(),
            None,
            undo.clone(),
            || {},
        );
        let got = events(save);
        assert!(
            matches!(
                &got[..],
                [ArchiveEvent::Landed { .. }, ArchiveEvent::Finished]
            ),
            "{got:?}"
        );
        let refused = undo_top(&undo).expect_err("another zip").to_string();
        let out = t.path().join("a deleted items.zip");
        assert!(
            refused.starts_with("it is not the compressed folder 'a.txt' was deleted from"),
            "{refused}"
        );
        assert!(
            refused.ends_with(&format!("What was deleted is now in {}.", out.display())),
            "{refused}"
        );
        assert_eq!(held(&out), ["a.txt"], "the copy is set out");
        assert_eq!(held(&zip), ["c.txt"]);
        assert!(!copy.exists());
        assert_eq!(undo.label(), None, "the Delete's step is gone");
    }

    #[test]
    fn undo_delete_lands_after_a_paste_into_the_zip_and_its_undo() {
        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[("c.txt", "c")]);
        let undo = crate::undo::SharedUndo::at(t.path().join("reprise-undo"));
        delete_kept(&zip, "a.txt", &undo);
        let adds = vec![Adding {
            dir: zip.with_file_name("src"),
            names: vec!["c.txt".into()],
            under: PathBuf::new(),
            over: Over::Replaces,
        }];
        let shown = Arc::new(archive::list(&zip, &meter()).expect("it lists"));
        let got = events(ArchiveJob::add_to_zip(zip.clone(), adds, shown, || {}));
        let [
            ArchiveEvent::Landed {
                undo: ForUndo::Entry(paste),
                ..
            },
            ArchiveEvent::Finished,
        ] = &got[..]
        else {
            panic!("a paste with an undo entry: {got:?}");
        };
        undo.push((**paste).clone());
        let (u, running) = undo.take().expect("Undo Copy");
        let (done, error, reversed) = u.reverse(None, false);
        assert!(error.is_none(), "Undo takes c.txt out: {error:?}");
        let lock = std::fs::File::create(t.path().join("reprise-undo.lock")).expect("the lock");
        let lock = Locked::try_new(lock, libc::LOCK_EX).expect("the lock is free");
        let left = undo.put_back(u, running, done, None, reversed);
        assert_eq!(left, None);
        assert!(undo.retrying(), "the explain waits for the history");
        drop(lock);
        undo.settle();
        undo_top(&undo).expect("Undo puts a.txt back");
        assert_eq!(held(&zip), ["a.txt", "b.txt"]);
    }

    #[test]
    fn undo_delete_lands_after_a_paste_that_adds_nothing_new_rewrote_the_zip() {
        let (t, zip) = zip_of(&[("a.txt", "a"), ("d/x.txt", "x")], &[]);
        std::fs::create_dir(zip.with_file_name("src").join("d")).expect("mkdir");
        let undo = crate::undo::SharedUndo::at(t.path().join("reprise-undo"));
        delete_kept(&zip, "a.txt", &undo);
        let adds = vec![Adding {
            dir: zip.with_file_name("src"),
            names: vec!["d".into()],
            under: PathBuf::new(),
            over: Over::Replaces,
        }];
        let shown = Arc::new(archive::list(&zip, &meter()).expect("it lists"));
        let got = events(ArchiveJob::add_to_zip(zip.clone(), adds, shown, || {}));
        let [
            ArchiveEvent::Landed {
                undo: ForUndo::Rewrote(at, rewrote),
                ..
            },
            ArchiveEvent::Finished,
        ] = &got[..]
        else {
            panic!("a rewrite with no undo entry: {got:?}");
        };
        assert_ne!(rewrote.read, rewrote.left, "the zip was written again");
        undo.explain(&[(at.clone(), *rewrote)]);
        undo_top(&undo).expect("Undo puts a.txt back");
        assert_eq!(held(&zip), ["a.txt", "d", "d/x.txt"]);
    }

    #[test]
    fn undo_of_a_delete_refuses_a_file_on_its_inode_written_since() {
        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[]);
        let gone = kept(&zip, &["a.txt"], &t.path().join("keep"));
        let same = std::fs::File::options()
            .write(true)
            .open(&zip)
            .expect("open");
        let later = std::time::SystemTime::now() + Duration::from_secs(60);
        same.set_modified(later).expect("set its time");
        let refused = put_back(&zip, &gone, &meter()).expect_err("another file");
        assert_eq!(
            refused.why(),
            "it is not the compressed folder 'a.txt' was deleted from: another file took its place since."
        );
    }

    #[test]
    fn an_undo_delete_that_can_never_land_sets_its_copy_beside_the_zip_and_older_undos_run() {
        type Spoil = fn(&Path, &Path, &Path);
        let other: Spoil = |zip, _, _| {
            let other = zip.with_file_name("other.zip");
            std::fs::copy(zip, &other).expect("copy");
            std::fs::rename(&other, zip).expect("rename");
        };
        let changed: Spoil = |_, copy, made| {
            by_hand(copy, &["-C", made.to_str().expect("utf-8"), "b.txt"]);
        };
        let gone: Spoil = |zip, _, _| std::fs::remove_file(zip).expect("remove");
        let cases = [
            (
                other,
                "it is not the compressed folder 'a.txt' was deleted from: another file took its \
                 place since.",
            ),
            (
                changed,
                "the copy of 'a.txt' kept for Undo is gone or has changed.",
            ),
            (gone, ""),
        ];
        for (spoil, why) in cases {
            let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[]);
            let undo = crate::undo::SharedUndo::at(t.path().join("reprise-undo"));
            let older = t.path().join("older");
            std::fs::create_dir(&older).expect("mkdir");
            let id = crate::undo::landed(&older).expect("an id").id;
            undo.push(crate::undo::Undoable::New(older, Some(id)));
            delete_kept(&zip, "a.txt", &undo);
            let copy = top_copy(&undo);
            spoil(&zip, &copy, &t.path().join("made"));
            let refused = undo_top(&undo).expect_err("Undo cannot land").to_string();
            let out = t.path().join("a deleted items.zip");
            assert!(refused.starts_with(why), "{refused}");
            assert!(
                refused.ends_with(&format!("What was deleted is now in {}.", out.display())),
                "{refused}"
            );
            assert!(held(&out).contains(&"a.txt".into()), "the copy is set out");
            assert!(!copy.exists());
            assert_eq!(
                undo.label(),
                Some(crate::undo::Label::New),
                "the Delete's step is gone"
            );
        }

        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[("a.txt", "new")]);
        let undo = crate::undo::SharedUndo::at(t.path().join("reprise-undo"));
        delete_kept(&zip, "a.txt", &undo);
        let copy = top_copy(&undo);
        let (_, rewrote) = pasting(&zip, &["a.txt"]).expect("a new a.txt");
        undo.explain(&[(zip.clone(), rewrote)]);
        let refused = undo_top(&undo).expect_err("a.txt is taken");
        assert!(crate::undo::CopyKept::of(&refused).is_some(), "{refused}");
        assert_eq!(
            undo.label(),
            Some(crate::undo::Label::Delete),
            "a name taken since keeps the step to try again"
        );
        assert!(copy.exists());
    }

    #[test]
    fn a_zip_missing_with_its_folder_or_from_a_folder_on_another_device_may_come_back() {
        let (t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b")], &[]);
        let (stick, away) = (t.path().join("stick"), t.path().join("away"));
        std::fs::create_dir(&stick).expect("mkdir");
        let zip = {
            let on_stick = stick.join("a.zip");
            std::fs::rename(&zip, &on_stick).expect("move");
            on_stick
        };
        let mut gone = kept(&zip, &["a.txt"], &t.path().join("keep"));
        std::fs::rename(&stick, &away).expect("the drive goes");
        assert!(!edits::never_back(&zip, &gone), "its folder went with it");
        std::fs::rename(&away, &stick).expect("the drive comes back");
        std::fs::remove_file(&zip).expect("remove");
        assert!(edits::never_back(&zip, &gone), "removed from its folder");
        gone.zip.dev ^= 1;
        assert!(
            !edits::never_back(&zip, &gone),
            "its folder is a mount point left behind"
        );
    }

    #[test]
    fn a_delete_past_what_the_copies_may_take_together_deletes_nothing_and_says_why() {
        let (t, zip) = zip_of(&[("a.txt", "a")], &[]);
        let keep = t.path().join("keep");
        std::fs::create_dir(&keep).expect("mkdir");
        let big =
            std::fs::File::create(keep.join(".deleted.0123456789abcdef.zip")).expect("a copy");
        big.set_len(edits::COPIES_MOST).expect("a sparse copy");
        let before = std::fs::read(&zip).expect("read");
        let refused = deleted(&zip, &["a.txt"], &keep).err().unwrap_or_default();
        assert!(
            refused.contains("the copies kept for earlier Deletes already take"),
            "{refused}"
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before);
    }

    #[test]
    fn a_rename_moves_a_folder_keeping_each_entrys_crc_and_mode_and_undo_moves_it_back() {
        let (_t, zip) = zip_of(
            &[("d/a.txt", "a"), ("d/sub/b.txt", "bb"), ("dx/c.txt", "c")],
            &[],
        );
        let before = (stored(&zip), modes(&zip));
        let Ok(Wrote::Renamed { from, now }) = renamed(&zip, "d", ODD) else {
            panic!("a rename with an undo entry");
        };
        let odd = |p: &str| format!("{ODD}{p}");
        assert_eq!(
            held(&zip),
            [odd("/a.txt"), odd("/sub/b.txt"), "dx/c.txt".into()]
        );
        rename_back(&zip, &from, &now, &meter()).expect("Undo renames it back");
        assert_eq!((stored(&zip), modes(&zip)), before);
    }

    #[test]
    fn a_rename_is_refused_onto_a_held_name_and_undo_once_the_entries_changed() {
        let (_t, zip) = zip_of(&[("a.txt", "a"), ("b.txt", "b"), ("l", "-> a.txt")], &[]);
        let before = std::fs::read(&zip).expect("read");
        assert_eq!(
            renamed(&zip, "a.txt", "b.txt").err().as_deref(),
            Some("it already holds an item named 'b.txt' there.")
        );
        assert_eq!(
            renamed(&zip, "a.txt", "l").err().as_deref(),
            Some("it already holds an item named 'l' there.")
        );
        for bad in ["..", ".", "", "x/y"] {
            assert_eq!(
                renamed(&zip, "a.txt", bad).err().as_deref(),
                Some("a name cannot hold a slash or be . or .."),
                "{bad:?}"
            );
        }
        assert_eq!(
            renamed(&zip, "a.txt", "a\\b").err().as_deref(),
            Some("a name cannot hold a \\, which a zip reads as a folder.")
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before);

        let Ok(Wrote::Renamed { from, now }) = renamed(&zip, "a.txt", "c.txt") else {
            panic!("a rename with an undo entry");
        };
        let src = zip.with_file_name("src");
        std::fs::write(src.join("c.txt"), "z").expect("write");
        paste(&zip, &["c.txt"]).expect("saved over");
        let before = std::fs::read(&zip).expect("read");
        let refused = rename_back(&zip, &from, &now, &meter()).expect_err("c.txt changed");
        assert_eq!(refused.why(), "'c.txt' has changed since it was renamed.");
        assert_eq!(std::fs::read(&zip).expect("read"), before);
    }

    #[test]
    fn a_password_adds_a_second_of_cpu_time_per_hundred_entries() {
        assert_eq!(key_secs(0), 0);
        assert_eq!(key_secs(1), 1);
        assert_eq!(key_secs(100_000), 1000);
    }

    #[test]
    fn the_deadline_counts_running_time_and_not_a_pause_or_a_question() {
        let m = Arc::new(Meter::default());
        m.ask_on_failure();
        m.set_paused(true);
        let watch = Watch::start(m.clone(), Duration::from_millis(300));
        std::thread::sleep(Duration::from_millis(900));
        m.ask(crate::progress::Cause::Item);
        m.set_paused(false);
        std::thread::sleep(Duration::from_millis(900));
        assert!(
            !watch.passed() && !m.cancelled(),
            "the rewrite keeps its time"
        );
        m.decide(Decision::Skip);
        let until = Instant::now() + Duration::from_secs(60);
        while !watch.passed() {
            assert!(Instant::now() < until, "the deadline passes once it runs");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(m.cancelled(), "a passed deadline cancels the meter");
    }
}
