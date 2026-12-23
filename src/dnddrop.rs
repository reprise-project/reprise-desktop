//! The desktop and the taskbar as the target of a drag. Over a desktop cell,
//! a folder icon, the Recycle Bin or Quick Launch a drag has no client focus,
//! so Reprise answers its source itself.
//!
//! The desktop's own drag (`dndsource`) answers with [`Answer`] too. For
//! another program's drag Reprise accepts the mime it reads the drag as
//! ([`reprisefs::dropdata`]) and names the action the held modifiers pick
//! ([`answer`]) through `dnd::DragSource`, which sends
//! `wl_data_source.target` and keeps Smithay's cancel from the source. On
//! release (`DndGrabHandler::dropped`, then an idle: the grab holds the
//! pointer's lock) the source hears the drop and is asked for the data over
//! a pipe, read on a thread (`fsjobs`); the drag ends without reaching any
//! client. Once the data is in (files arrive as a document portal key traded
//! for paths), the source hears the drop is done with the action it took and
//! the drop runs through the desktop's put path (`State::perform_all`).
//!
//! Portal files, and those a sandboxed program names, are only ever copied: the portal lent them
//! read-only. A key that brings no files is followed by a second read of the drag's URI list.

use std::os::fd::OwnedFd;
use std::time::Duration;

use reprisefs::{
    dragpicture,
    dropdata::{self, Dropped},
};
use reprisekit::tr;
use smithay::{
    input::dnd::{DndAction, Source},
    reexports::calloop::timer::{TimeoutAction, Timer},
    reexports::wayland_server::protocol::wl_data_device_manager::DndAction as WlDndAction,
    utils::IsAlive,
};

use crate::{
    compositor::State,
    dnd::DragSource as SeatSource,
    dragview::{self, DragSource, DropOp, DropTarget},
    input::BTN_LEFT,
    keys,
};

const NONE: DndAction = DndAction::None;
const COPY: DndAction = DndAction::Copy;
const MOVE: DndAction = DndAction::Move;
const ASK: DndAction = DndAction::Ask;

/// The most a drop's data may be: a list of paths or links. The picture beside a link may take
/// [`dragpicture::MAX_BYTES`].
pub(crate) const MAX_BYTES: usize = 1 << 20;
pub(crate) const READ_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Put the files with this op; None takes [`natural_op`].
    Put(Option<DropOp>),
    /// Open the drop menu with this op's row as the default; None bolds the natural one.
    Ask(Option<DropOp>),
    Link,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    pub action: DndAction,
    pub plan: Plan,
}

impl Answer {
    pub fn cursor(&self) -> &'static [&'static str] {
        match self.plan {
            Plan::Link | Plan::Ask(Some(DropOp::Shortcut)) | Plan::Put(Some(DropOp::Shortcut)) => {
                crate::dnd::cursor_for(true, ASK, true)
            }
            Plan::Ask(_) => crate::dnd::cursor_for(true, ASK, false),
            Plan::Put(_) => crate::dnd::cursor_for(true, self.action, false),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Place,
    /// A zip or a launcher icon: copies of files only.
    Zip,
    Trash,
    Quick,
}

impl Spot {
    pub fn of(target: &DropTarget) -> Spot {
        match target {
            DropTarget::Desktop(_) | DropTarget::Folder(_) => Spot::Place,
            DropTarget::Zip(_) | DropTarget::Launch { .. } => Spot::Zip,
            DropTarget::Trash => Spot::Trash,
            DropTarget::Quick(_) | DropTarget::Pin { .. } => Spot::Quick,
        }
    }
}

fn allows(allowed: WlDndAction, action: DndAction) -> bool {
    action != NONE && allowed.contains(action.into())
}

/// Reprise's answer to a drag of web links (`links`) or files over a `spot`,
/// held with the left button (`left`) and modifiers, from a source allowing
/// `allowed`. None refuses the drag.
///
/// On a desktop cell or folder icon Ctrl copies and Shift moves, each only
/// when the source allows it; Alt or Ctrl+Shift, and the right button, ask
/// with the drop menu (a shortcut drag with Create Shortcuts Here as default);
/// with no modifier the natural op decides at the drop. A link becomes a link
/// file, a copy. The Recycle Bin only moves (Ctrl or Alt refuses), Quick
/// Launch only copies (Shift refuses); neither takes a link. A zip or a
/// launcher takes a copy of files whatever is held, and no link. The Recycle Bin refuses its
/// own items (`dropdata::BIN_FILES`), which are in it already.
pub fn answer(
    mime: &str,
    spot: Spot,
    left: bool,
    (ctrl, shift, alt): (bool, bool, bool),
    allowed: WlDndAction,
) -> Option<Answer> {
    let links = dropdata::is_link_mime(mime);
    if mime == dropdata::BIN_FILES && spot == Spot::Trash {
        return None;
    }
    let first = |wanted: &[DndAction]| wanted.iter().copied().find(|a| allows(allowed, *a));
    let forced = if left {
        reprisefs::ops::modifier_op(ctrl, shift, alt)
    } else {
        None
    };
    let (plan, wanted): (Plan, &[DndAction]) = match (spot, links) {
        (Spot::Place, true) => (Plan::Link, &[COPY]),
        (_, true) => return None,
        (Spot::Zip, false) => (Plan::Put(Some(DropOp::Copy)), &[COPY]),
        (Spot::Trash, false) => match forced {
            None | Some(DropOp::Move) => (Plan::Put(Some(DropOp::Move)), &[MOVE]),
            Some(_) => return None,
        },
        (Spot::Quick, false) => match forced {
            Some(DropOp::Move) => return None,
            _ => (Plan::Put(Some(DropOp::Copy)), &[COPY]),
        },
        (Spot::Place, false) if !left => (Plan::Ask(None), &[ASK, MOVE, COPY]),
        (Spot::Place, false) => match forced {
            Some(DropOp::Shortcut) => (Plan::Ask(Some(DropOp::Shortcut)), &[ASK, COPY, MOVE]),
            Some(DropOp::Copy) => (Plan::Put(Some(DropOp::Copy)), &[COPY]),
            Some(DropOp::Move) => (Plan::Put(Some(DropOp::Move)), &[MOVE]),
            None => (Plan::Put(None), &[MOVE, COPY]),
        },
    };
    first(wanted).map(|action| Answer { action, plan })
}

/// `answer` to a browser's drag ([`dropdata::from_browser`]): a copy where the drive would choose,
/// as [`State::drop_received`] settles it.
fn to_browser(answer: Answer, allowed: WlDndAction) -> Answer {
    match answer.plan {
        Plan::Put(None) if allows(allowed, COPY) => Answer {
            action: COPY,
            ..answer
        },
        _ => answer,
    }
}

pub fn natural_op(same_device: bool, allowed: WlDndAction) -> DropOp {
    if same_device && allows(allowed, MOVE) || !allows(allowed, COPY) {
        DropOp::Move
    } else {
        DropOp::Copy
    }
}

/// A shortcut leaves the source's file where it is, so it is reported as a copy.
pub fn reported(op: DropOp) -> DndAction {
    match op {
        DropOp::Move => MOVE,
        DropOp::Copy | DropOp::Shortcut => COPY,
    }
}

/// None when the source allows nothing that fits (the drop is cancelled). A
/// move of files already in the target's folder moves nothing, so it is
/// reported as a copy.
pub fn report(op: DropOp, in_place: bool, allowed: WlDndAction) -> Option<DndAction> {
    let action = match op {
        DropOp::Move if in_place => COPY,
        op => reported(op),
    };
    allows(allowed, action).then_some(action)
}

pub fn menu_rows(allowed: WlDndAction) -> dragview::Allowed {
    dragview::Allowed {
        copy: allows(allowed, COPY),
        moves: allows(allowed, MOVE),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    Put(DropOp),
    Ask(DropOp),
    Refuse,
}

/// `same_device` is whether the first file sits on the target's file system.
/// A link drag's files are only copied, since the source heard a copy.
pub fn settle(plan: Plan, same_device: bool, allowed: WlDndAction) -> Settle {
    let natural = natural_op(same_device, allowed);
    let (op, ask) = match plan {
        Plan::Link => (DropOp::Copy, false),
        Plan::Put(Some(op)) => (op, false),
        Plan::Put(None) => (natural, false),
        Plan::Ask(Some(op)) if allows(allowed, reported(op)) => (op, true),
        Plan::Ask(_) => (natural, true),
    };
    match (allows(allowed, reported(op)), ask) {
        (false, _) => Settle::Refuse,
        (true, false) => Settle::Put(op),
        (true, true) => Settle::Ask(op),
    }
}

/// A source that names none (never called `set_actions`) allows a copy.
pub fn source_actions(actions: &[DndAction]) -> WlDndAction {
    let mask = actions
        .iter()
        .fold(WlDndAction::empty(), |m, a| m | WlDndAction::from(*a));
    if mask.is_empty() {
        WlDndAction::Copy
    } else {
        mask
    }
}

/// Files through the portal, or named by a `sandboxed` program, are never moved, since the
/// portal lent them read-only.
pub fn read_as(actions: WlDndAction, mime: Option<&str>, sandboxed: bool) -> WlDndAction {
    if sandboxed || mime == Some(dropdata::FILE_TRANSFER) {
        actions - WlDndAction::Move
    } else {
        actions
    }
}

fn heard(mime: Option<&'static str>, answer: Option<Answer>) -> (Option<&'static str>, DndAction) {
    match (mime, answer) {
        (Some(mime), Some(a)) => (Some(mime), a.action),
        _ => (None, NONE),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Over {
    target: DropTarget,
    mime: Option<&'static str>,
    answer: Option<Answer>,
    allowed: WlDndAction,
}

pub struct Receiving {
    id: u64,
    source: SeatSource,
    mime: &'static str,
    /// The drag offers a URI list: read when a portal key brings no files.
    uris: bool,
    /// The drag is a browser's ([`dropdata::from_browser`]).
    browser: bool,
    target: DropTarget,
    answer: Answer,
    allowed: WlDndAction,
    at: (i32, i32),
    /// The drop menu is asking about this drop: Some(false) while open, Some(true) once closed with its pick (if any) due.
    waiting: Option<bool>,
    links: Vec<Dropped>,
    in_place: bool,
    /// A read waiting for a drop thread holds a `Weak` of it and is dropped once the drop is.
    alive: std::sync::Arc<()>,
}

/// Where a drop's data comes from.
enum Reading {
    Pipe(OwnedFd),
    /// Read while the drag hovered.
    Peeked(Vec<u8>),
}

/// Types a drag of web links offers besides a URI list.
const WEB_LINK_TYPES: [&str; 2] = [dropdata::MOZ_URL, "_NETSCAPE_URL"];

/// Another program's URI list, read once its drag reaches a target that takes no web address.
struct Peek {
    source: SeatSource,
    /// The list's bytes, Err when it could not be read; None while it is read.
    list: Option<Result<Vec<u8>, ()>>,
    /// A read waiting for a drop thread is dropped once the peek is.
    _alive: std::sync::Arc<()>,
}

impl Peek {
    /// Whether the list names a file; true when it could not be read, None while it is read.
    fn files(&self) -> Option<bool> {
        Some(match self.list.as_ref()? {
            Ok(bytes) => (dropdata::decode(dropdata::URI_LIST, bytes).iter())
                .any(|d| matches!(d, Dropped::File(_))),
            Err(()) => true,
        })
    }
}

#[derive(Default)]
pub struct Drops {
    over: Option<Over>,
    peek: Option<Peek>,
    /// A drag over a dialog's text field (`dialogdrop`).
    pub field: Option<crate::dialogdrop::FieldOver>,
    receiving: Vec<Receiving>,
    next: u64,
}

/// What cannot go on `target` is dropped: a folder on its own icon, a zip or a folder holding it on
/// the zip's icon, a launcher on its own icon, and links and pictures anywhere but a desktop cell or folder
/// icon.
fn split(items: Vec<Dropped>, target: &DropTarget) -> (Vec<DragSource>, Vec<Dropped>) {
    let mut files = Vec::new();
    let mut links = Vec::new();
    for item in items {
        match item {
            Dropped::File(path) if matches!(target, DropTarget::Folder(d) if same_path(d, &path)) =>
                {}
            Dropped::File(path) if matches!(target, DropTarget::Zip(z) if holds(&path, z)) => {}
            Dropped::File(path) if matches!(target, DropTarget::Launch { path: own, .. } if same_path(own, &path)) =>
                {}
            Dropped::File(path) => files.push(DragSource::file(path)),
            link if Spot::of(target) == Spot::Place => links.push(link),
            Dropped::Url { .. } | Dropped::Picture { .. } => {}
        }
    }
    (files, links)
}

/// A drop's items sorted against its target: read off the loop, as it stats the files and resolves
/// their folders, which a file on a mount that never answers holds.
#[derive(Debug)]
struct Sorted {
    /// The drag brought no item at all.
    nothing: bool,
    files: Vec<DragSource>,
    links: Vec<Dropped>,
    /// The first file sits on the target folder's file system.
    same: bool,
    /// Every file sits in the target folder already.
    in_place: bool,
    /// What the files are on disk against the target folder.
    found: crate::dragview::Found,
}

/// `items` dropped on `target`, whose folder is `dir`.
fn sort(items: Vec<Dropped>, target: &DropTarget, dir: Option<&std::path::Path>) -> Sorted {
    let nothing = items.is_empty();
    let (files, links) = split(items, target);
    let same = files
        .first()
        .is_none_or(|f| dir.is_none_or(|d| reprisefs::ops::same_device(f.path(), d)));
    let paths: Vec<std::path::PathBuf> = files.iter().map(|f| f.path().to_path_buf()).collect();
    let found = match dir {
        Some(d) => crate::dragview::in_folder(paths.clone(), d),
        None => Default::default(),
    };
    let in_place = !paths.is_empty() && paths.iter().all(|p| found.here.contains(p));
    Sorted {
        nothing,
        files,
        links,
        same,
        in_place,
        found,
    }
}

/// Whether `source` writes its files after the drag starts ([`dropdata::STAGED`]); it tells itself
/// why they did not come.
fn is_staged(source: &SeatSource) -> bool {
    !source.mark().sandboxed()
        && (source.metadata()).is_some_and(|m| dropdata::staged(&m.mime_types))
}

/// The picture read off `pipe` as `mime` beside the link `items`, which stay the drop when it does
/// not come whole ([`dragpicture`]).
fn with_picture(items: Vec<Dropped>, pipe: Option<(String, OwnedFd)>) -> Vec<Dropped> {
    let Some((mime, read)) = pipe else {
        return items;
    };
    match reprisefs::pipe::read_bounded(&read, dragpicture::MAX_BYTES, READ_TIMEOUT) {
        Ok(bytes) => match dragpicture::dropped(&mime, bytes.into(), &items) {
            Some(picture) => vec![picture],
            None => items,
        },
        Err(e) => {
            log::warn!("drop: reading the dragged picture: {e}");
            items
        }
    }
}

/// Whether `zip` is `path` or sits inside it, through links alike.
fn holds(path: &std::path::Path, zip: &std::path::Path) -> bool {
    match (std::fs::canonicalize(path), std::fs::canonicalize(zip)) {
        (Ok(p), Ok(z)) => z.starts_with(p),
        _ => zip.starts_with(path),
    }
}

/// Tests: the document portal's root for drops and pastes checked off the loop, so it reaches the
/// worker.
#[cfg(test)]
static TEST_DOCUMENT_ROOT: std::sync::Mutex<Option<std::path::PathBuf>> =
    std::sync::Mutex::new(None);

/// Tests: sets [`TEST_DOCUMENT_ROOT`] to a root holding `abc/x.png`, lent to `org.example.App`,
/// and `def/x.png`, lent to `org.example.Other`. Every test that sets the root sets this one.
#[cfg(test)]
pub(crate) fn test_document_root() -> std::path::PathBuf {
    let root = crate::harness::scratch().join("document-root");
    for (doc, app) in [("abc", "org.example.App"), ("def", "org.example.Other")] {
        std::fs::create_dir_all(root.join(doc)).unwrap();
        std::fs::write(root.join(doc).join("x.png"), b"png").unwrap();
        std::fs::create_dir_all(root.join("by-app").join(app).join(doc)).unwrap();
    }
    *TEST_DOCUMENT_ROOT.lock().unwrap() = Some(root.clone());
    root
}

pub(crate) fn document_root() -> std::path::PathBuf {
    #[cfg(test)]
    if let Some(root) = TEST_DOCUMENT_ROOT.lock().unwrap().clone() {
        return root;
    }
    dropdata::document_root()
}

fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// A document portal key is traded for its files, which blocks on the bus: runs off the loop.
/// A sandboxed program's link that names a file holds no item, which leaves the picture beside it;
/// any other list of its is taken only when [`dropdata::all_lent`] to its `mark`'s app.
fn items(mime: &str, bytes: &[u8], mark: &dropdata::Mark) -> std::io::Result<Vec<Dropped>> {
    if mime != dropdata::FILE_TRANSFER {
        let items = dropdata::decode(mime, bytes);
        if !mark.sandboxed() {
            return Ok(items);
        }
        let web = dropdata::web_only(&items);
        if dropdata::is_link_mime(mime) {
            if !web {
                log::warn!("drop: a sandboxed program's link names a file");
                return Ok(Vec::new());
            }
            return Ok(items);
        }
        if (items.is_empty() || !web) && !dropdata::all_lent(&document_root(), mark.app(), &items) {
            return Err(std::io::Error::other(
                "a sandboxed program's list names files the document portal does not lend it",
            ));
        }
        return Ok(items);
    }
    Ok(portal_files(bytes)?
        .into_iter()
        .map(Dropped::File)
        .collect())
}

/// The files a document portal key in `bytes` stands for; blocks on the bus.
pub(crate) fn portal_files(bytes: &[u8]) -> std::io::Result<Vec<std::path::PathBuf>> {
    use reprisebus::filetransfer;
    let key = filetransfer::decode_key(bytes)
        .ok_or_else(|| std::io::Error::other("no file transfer key"))?;
    let ft =
        filetransfer::shared().ok_or_else(|| std::io::Error::other("no file transfer portal"))?;
    let files = ft
        .retrieve(&key)
        .map_err(|e| std::io::Error::other(format!("file transfer {key}: {e}")))?;
    if files.is_empty() {
        return Err(std::io::Error::other(format!(
            "file transfer {key}: no files"
        )));
    }
    Ok(files)
}

/// The types of `offered` Reprise reads `source`'s drop as. A sandboxed program's URI list is
/// taken only for document portal files ([`items`]), so a link it also offers drops as the link.
/// A drag from no web page that has a portal key is a download's: the key brings the file.
fn readable(source: &SeatSource, mut offered: Vec<String>) -> Vec<String> {
    let has = |mime| offered.iter().any(|m| m == mime);
    let download = has(dropdata::FILE_TRANSFER) && !has(dropdata::HTML);
    if source.sandboxed() && has(dropdata::MOZ_URL) && !(download && has(dropdata::URI_LIST)) {
        offered.retain(|m| m != dropdata::URI_LIST);
    }
    offered
}

/// The error box's title for a drop given up before its op was settled.
fn give_up_title(plan: Plan) -> String {
    match plan {
        Plan::Put(Some(op)) | Plan::Ask(Some(op)) => op.failure_title(),
        Plan::Link => DropOp::Shortcut.failure_title(),
        Plan::Put(None) | Plan::Ask(None) => DropOp::Copy.failure_title(),
    }
}

/// A source gone meanwhile hears nothing.
fn end(r: Receiving, action: Option<DndAction>) {
    if !r.source.alive() {
        return;
    }
    match action {
        Some(action) => {
            r.source.choose_action(action);
            r.source.finished();
        }
        None => r.source.refuse(),
    }
}

impl State {
    /// Another program's drag is over Reprise's drawing at `pos`: answer the
    /// source for the target there and draw the folder icon under it selected.
    /// Returns the answer's cursor, or None where nothing takes the drop. A URI
    /// list of web addresses only is refused where only files go, once read
    /// ([`State::holds_no_files`]).
    pub fn drop_over(
        &mut self,
        source: &SeatSource,
        hit: &crate::input::Hit,
        pos: smithay::utils::Point<f64, smithay::utils::Logical>,
    ) -> Option<&'static [&'static str]> {
        if let Some(cursor) = self.field_over(source, hit, pos) {
            return Some(cursor);
        }
        let Some(target) = self.drop_target_on(&[], hit, pos) else {
            self.drop_left();
            return None;
        };
        let meta = source.metadata().unwrap_or_default();
        let web_links = (meta.mime_types.iter()).any(|m| WEB_LINK_TYPES.contains(&m.as_str()));
        let browser = dropdata::from_browser(&meta.mime_types);
        let mime = dropdata::pick_mime(&readable(source, meta.mime_types));
        let allowed = read_as(source_actions(&meta.dnd_actions), mime, source.sandboxed());
        let mods = self.drag_mods();
        let left = self.drag_button() == Some(BTN_LEFT);
        let answer = mime.and_then(|mime| {
            answer(
                mime,
                Spot::of(&target),
                left,
                (
                    mods & keys::MOD_CTRL != 0,
                    mods & keys::MOD_SHIFT != 0,
                    mods & keys::MOD_ALT != 0,
                ),
                allowed,
            )
        });
        let answer = match browser {
            true => answer.map(|a| to_browser(a, allowed)),
            false => answer,
        };
        let answer = answer.filter(|_| !self.holds_no_files(source, mime, web_links, &target));
        let now = heard(mime, answer);
        let before = self.dnd.drops.over.take();
        if before.as_ref().map(|o| heard(o.mime, o.answer)) != Some(now) {
            source.accepted(now.0.map(String::from));
            source.choose_action(now.1);
        }
        self.drop_hilite(answer.is_some().then_some(&target));
        self.dnd.drops.over = Some(Over {
            target,
            mime,
            answer,
            allowed,
        });
        answer.map(|a| a.cursor())
    }

    /// Whether `source`'s URI list (`mime`) is known to name no file, over a `target` that takes no
    /// web address. Only a drag that also offers `web_links` is read before its drop, as reading
    /// may make the source work (extract or save a file); the list is read the first time the drag
    /// reaches such a target and kept for the rest of the drag. Until it is in, the drag is taken.
    fn holds_no_files(
        &mut self,
        source: &SeatSource,
        mime: Option<&str>,
        web_links: bool,
        target: &DropTarget,
    ) -> bool {
        if Spot::of(target) == Spot::Place || mime != Some(dropdata::URI_LIST) || !web_links {
            return false;
        }
        match &self.dnd.drops.peek {
            Some(peek) if peek.source.same_drag(source) => peek.files() == Some(false),
            _ => {
                self.peek_files(source);
                false
            }
        }
    }

    fn peek_files(&mut self, source: &SeatSource) {
        let alive = std::sync::Arc::new(());
        let wanted = std::sync::Arc::downgrade(&alive);
        self.dnd.drops.peek = Some(Peek {
            source: source.clone(),
            list: None,
            _alive: alive,
        });
        let (read, write) = match std::io::pipe() {
            Ok((r, w)) => (OwnedFd::from(r), OwnedFd::from(w)),
            Err(e) => {
                log::warn!("drop: pipe: {e}");
                return;
            }
        };
        source.send(dropdata::URI_LIST, write);
        let peeked = source.clone();
        let work = move || -> crate::fsjobs::OnLoop {
            let list = reprisefs::pipe::read_bounded(&read, MAX_BYTES, READ_TIMEOUT);
            Box::new(move |state| state.drop_peeked(&peeked, list))
        };
        self.spawn_drop_job(work, Some(Box::new(move || wanted.strong_count() > 0)));
    }

    /// The read of `source`'s URI list is in: a list of web addresses only is refused over the
    /// target the drag is on, and a list that cannot be read stays taken.
    fn drop_peeked(&mut self, source: &SeatSource, list: std::io::Result<Vec<u8>>) {
        let Some(peek) = (self.dnd.drops.peek.as_mut()).filter(|p| p.source.same_drag(source))
        else {
            return;
        };
        peek.list = Some(list.map_err(|e| log::warn!("drop: reading the dragged list: {e}")));
        if peek.files() == Some(false) {
            self.reprise_over_again();
        }
    }

    /// Tests: what the read of the drag's URI list found ([`Peek::files`]).
    #[cfg(test)]
    pub(crate) fn peeked_files(&self) -> Option<bool> {
        self.dnd.drops.peek.as_ref()?.files()
    }

    /// The drag left Reprise's targets: the source hears nothing takes it here, and the folder icon resets.
    pub fn drop_left(&mut self) {
        self.target_left();
        self.field_left();
    }

    pub(crate) fn target_left(&mut self) {
        let Some(was) = self.dnd.drops.over.take() else {
            return;
        };
        if was.answer.is_some()
            && let Some(source) = self.drag_source()
        {
            source.forget_target();
            source.choose_action(NONE);
        }
        self.drop_hilite(None);
    }

    /// Runs under the pointer's lock (no pointer calls). `dropped`: it landed on a
    /// Reprise target, whose data is asked for from an idle. Such a drop counts as input to
    /// Reprise, as a press on the target would.
    pub fn drop_drag_ended(&mut self, source: &SeatSource, dropped: bool) {
        let peeked = (self.dnd.drops.peek.take())
            .filter(|p| p.source.same_drag(source))
            .and_then(|p| p.list?.ok());
        if dropped {
            self.input_to_reprise();
        }
        if self.field_drag_ended(source, dropped) {
            return;
        }
        let Some(over) = self.dnd.drops.over.take() else {
            return;
        };
        self.drop_hilite(None);
        if dropped {
            let source = source.clone();
            self.handle
                .insert_idle(move |state| state.drop_released(source, over, peeked));
        }
    }

    /// `peeked`: the URI list read while the drag hovered, read again only without it.
    fn drop_released(&mut self, source: SeatSource, over: Over, peeked: Option<Vec<u8>>) {
        let (Some(answer), Some(mime)) = (over.answer, over.mime) else {
            return;
        };
        if !source.alive() {
            return;
        }
        if self.desktop_locked() {
            source.refuse();
            return;
        }
        let offered = source.metadata().unwrap_or_default().mime_types;
        let pos = self.pointer_location();
        let id = self.dnd.drops.next;
        self.dnd.drops.next += 1;
        source.drop_performed();
        self.dnd.drops.receiving.push(Receiving {
            id,
            source: source.clone(),
            mime,
            uris: offered.iter().any(|m| m == dropdata::URI_LIST),
            browser: dropdata::from_browser(&offered),
            target: over.target,
            answer,
            allowed: over.allowed,
            at: (pos.x as i32, pos.y as i32),
            waiting: None,
            links: Vec::new(),
            in_place: false,
            alive: std::sync::Arc::new(()),
        });
        let peeked = peeked.filter(|_| mime == dropdata::URI_LIST);
        self.receive_drop(id, &source, mime, peeked);
    }

    /// Reads the drop as `mime`, from the source unless `peeked` holds what it reads.
    fn receive_drop(
        &mut self,
        id: u64,
        source: &SeatSource,
        mime: &'static str,
        peeked: Option<Vec<u8>>,
    ) {
        let read = match peeked {
            Some(bytes) => Reading::Peeked(bytes),
            None => match std::io::pipe() {
                Ok((r, w)) => {
                    source.send(mime, OwnedFd::from(w));
                    Reading::Pipe(OwnedFd::from(r))
                }
                Err(e) => {
                    log::warn!("drop: pipe: {e}");
                    self.drop_received(id, Err(e));
                    return;
                }
            },
        };
        let found = (self.dnd.drops.receiving.iter())
            .find(|r| r.id == id)
            .map(|r| (r.target.clone(), std::sync::Arc::downgrade(&r.alive)));
        let Some((target, alive)) = found else {
            return;
        };
        let pictured = mime == dropdata::MOZ_URL
            && (source.metadata()).is_some_and(|m| dragpicture::mime(&m.mime_types).is_some());
        let mark = source.mark();
        // A copy out of a compressed folder writes its files while the drop waits for them.
        let staged = is_staged(source);
        let dir = self.drop_dir(&target);
        let wait = if staged {
            dropdata::STAGED_WAIT
        } else {
            READ_TIMEOUT
        };
        let work = move || -> crate::fsjobs::OnLoop {
            let bytes = match read {
                Reading::Pipe(read) => reprisefs::pipe::read_bounded(&read, MAX_BYTES, wait),
                Reading::Peeked(bytes) => Ok(bytes),
            };
            let got = match bytes.and_then(|bytes| items(mime, &bytes, &mark)) {
                Ok(items) if pictured && dropdata::web_only(&items) => {
                    return Box::new(move |state| state.receive_picture(id, items));
                }
                got => got.map(|items| sort(items, &target, dir.as_deref())),
            };
            Box::new(move |state| state.drop_received(id, got))
        };
        // A long wait takes a drop read's thread, not one of the file jobs'.
        let deadline = if staged || pictured {
            let wanted = Box::new(move || alive.strong_count() > 0);
            self.spawn_drop_job(work, Some(wanted));
            wait.max(2 * READ_TIMEOUT) + self.fsjobs.deadline()
        } else {
            self.spawn_fs_job(work);
            self.fsjobs.deadline()
        };
        let deadline = Timer::from_duration(deadline);
        let armed = self.handle.insert_source(deadline, move |_, _, state| {
            state.drop_gave_up(id);
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            log::warn!("drop: no deadline for drop {id}: {}", e.error);
        }
    }

    /// The folder a drop on `target` lands in, None on a target that is none.
    fn drop_dir(&self, target: &DropTarget) -> Option<std::path::PathBuf> {
        match target {
            DropTarget::Folder(dir) => Some(dir.clone()),
            DropTarget::Desktop(_) => self.desktop.as_ref().map(|v| v.dir.clone()),
            DropTarget::Quick(_)
            | DropTarget::Pin { .. }
            | DropTarget::Trash
            | DropTarget::Zip(_)
            | DropTarget::Launch { .. } => None,
        }
    }

    /// Reads the picture beside the link `items` of drop `id`, within the deadline
    /// [`State::receive_drop`] set. It is asked for only once the link is in: an X11 source answers
    /// one request at a time, and a second one replaces the first.
    fn receive_picture(&mut self, id: u64, items: Vec<Dropped>) {
        let Some(r) = self.dnd.drops.receiving.iter().find(|r| r.id == id) else {
            return;
        };
        let (source, target) = (r.source.clone(), r.target.clone());
        let alive = std::sync::Arc::downgrade(&r.alive);
        let offered = source.metadata().map(|m| m.mime_types);
        let picture = (offered.as_deref())
            .and_then(dragpicture::mime)
            .and_then(|mime| {
                let (r, w) = std::io::pipe()
                    .inspect_err(|e| log::warn!("drop: pipe: {e}"))
                    .ok()?;
                source.send(mime, OwnedFd::from(w));
                Some((mime.to_string(), OwnedFd::from(r)))
            });
        let dir = self.drop_dir(&target);
        let work = move || -> crate::fsjobs::OnLoop {
            let got = Ok(sort(with_picture(items, picture), &target, dir.as_deref()));
            Box::new(move |state| state.drop_received(id, got))
        };
        self.spawn_drop_job(work, Some(Box::new(move || alive.strong_count() > 0)));
    }

    /// A drop whose data is still being read and sorted at its deadline (its target folder sits
    /// on a mount that stopped answering) is refused with an error box; [`State::drop_received`]
    /// drops its answer whenever it comes.
    fn drop_gave_up(&mut self, id: u64) {
        let drops = &mut self.dnd.drops.receiving;
        let Some(i) = drops.iter().position(|r| r.id == id && r.waiting.is_none()) else {
            return;
        };
        let r = drops.remove(i);
        log::warn!(
            "drop: gave up on drop {id} after {:?}",
            self.fsjobs.deadline()
        );
        let title = give_up_title(r.answer.plan);
        end(r, None);
        self.fsjobs.drop_unwanted();
        let text = reprisefs::deadline::not_responding(true, false);
        self.open_dialog(crate::dialog::Dialog::error(&title, text));
    }

    /// The source hears the drop is done (or cancelled) with the action taken,
    /// then the drop is carried out. A drop the menu asks about ends once answered.
    fn drop_received(&mut self, id: u64, got: std::io::Result<Sorted>) {
        let drops = &mut self.dnd.drops.receiving;
        let Some(i) = drops.iter().position(|r| r.id == id) else {
            return;
        };
        let mut r = drops.remove(i);
        let sorted = match got {
            Ok(sorted) => sorted,
            Err(e) => {
                log::warn!("drop: reading the dragged data as {}: {e}", r.mime);
                if r.mime == dropdata::FILE_TRANSFER && r.uris && r.source.alive() {
                    r.mime = dropdata::URI_LIST;
                    let source = r.source.clone();
                    self.dnd.drops.receiving.push(r);
                    self.receive_drop(id, &source, dropdata::URI_LIST, None);
                    return;
                }
                sort(Vec::new(), &DropTarget::Trash, None)
            }
        };
        let target = r.target.clone();
        let Sorted {
            nothing,
            files,
            links,
            same,
            in_place,
            found,
        } = sorted;
        let allowed = r.allowed;
        let plan = if files.is_empty() {
            Plan::Link
        } else {
            r.answer.plan
        };
        let settled = if files.is_empty() && links.is_empty() {
            Settle::Refuse
        } else {
            // A browser's files are moved only where that leaves them as they are.
            settle(plan, same && (in_place || !r.browser), allowed)
        };
        match settled {
            Settle::Refuse => {
                let told = is_staged(&r.source);
                end(r, None);
                if nothing && !told {
                    self.open_dialog(crate::dialog::Dialog::error(
                        &tr!("drop-brought-nothing-title"),
                        tr!("drop-brought-nothing"),
                    ));
                }
            }
            Settle::Put(op) => {
                let action = report(op, in_place, allowed);
                end(r, action);
                if action.is_some() {
                    self.put_links(links, &target);
                    if !files.is_empty() {
                        self.put_all(&files, &target, op, &found);
                    }
                }
            }
            // The source hears how the drop ends once the menu is answered or closed without one; the links wait too.
            Settle::Ask(default) => {
                self.cancel_waiting_drop();
                r.links = links;
                r.in_place = in_place;
                let at = r.at;
                self.dnd.drops.receiving.push(r);
                self.drags.pending_drop = Some((files, target));
                self.open_drop_menu(at, default, menu_rows(allowed));
                let drops = &mut self.dnd.drops.receiving;
                match drops.iter().position(|r| r.id == id) {
                    Some(i) if self.menus.is_empty() => {
                        let r = drops.remove(i);
                        self.drags.pending_drop = None;
                        end(r, None);
                    }
                    Some(i) => drops[i].waiting = Some(false),
                    None => {}
                }
            }
        }
    }

    fn take_waiting_drop(&mut self) -> Option<Receiving> {
        let drops = &mut self.dnd.drops.receiving;
        let i = drops.iter().position(|r| r.waiting.is_some())?;
        Some(drops.remove(i))
    }

    /// The drop menu was answered with `op` (None: Cancel). A drop from another
    /// program ends with it if its source allows and is still there, else it is
    /// cancelled; its links are made then. True when the drop goes ahead (the
    /// desktop's own drags always do).
    pub fn drop_menu_answered(&mut self, op: Option<DropOp>) -> bool {
        let Some(mut r) = self.take_waiting_drop() else {
            return op.is_some();
        };
        let action = op
            .filter(|_| r.source.alive())
            .and_then(|op| report(op, r.in_place, r.allowed));
        let (links, target) = (std::mem::take(&mut r.links), r.target.clone());
        end(r, action);
        if action.is_some() {
            self.put_links(links, &target);
        }
        action.is_some()
    }

    /// A pick that closed the menu runs right after; a drop still waiting when the loop idles was dismissed and is cancelled.
    pub fn drop_menu_closed(&mut self) {
        let mut any = false;
        for r in self
            .dnd
            .drops
            .receiving
            .iter_mut()
            .filter(|r| r.waiting.is_some())
        {
            r.waiting = Some(true);
            any = true;
        }
        if any {
            self.handle.insert_idle(|state| {
                let drops = &mut state.dnd.drops.receiving;
                while let Some(i) = drops.iter().position(|r| r.waiting == Some(true)) {
                    let r = drops.remove(i);
                    state.drags.pending_drop = None;
                    end(r, None);
                }
            });
        }
    }

    pub fn cancel_waiting_drop(&mut self) {
        while let Some(r) = self.take_waiting_drop() {
            end(r, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dropdata::{BIN_FILES, MOZ_URL, URI_LIST};

    const ALL: WlDndAction = WlDndAction::Copy
        .union(WlDndAction::Move)
        .union(WlDndAction::Ask);
    const W_COPY: WlDndAction = WlDndAction::Copy;
    const W_MOVE: WlDndAction = WlDndAction::Move;
    const W_ASK: WlDndAction = WlDndAction::Ask;
    const W_NONE: WlDndAction = WlDndAction::empty();
    const NO_MODS: (bool, bool, bool) = (false, false, false);

    /// `source`'s drag over what lies at `at`.
    fn over(
        state: &mut State,
        source: &SeatSource,
        at: smithay::utils::Point<f64, smithay::utils::Logical>,
    ) -> Option<&'static [&'static str]> {
        state.drop_over(source, &state.scene_hit(at), at)
    }

    /// Closes every box up, which would take the next drop, and counts them.
    fn close_boxes(state: &mut State) -> usize {
        let up = state.dialogs.views.len();
        (0..up).rev().for_each(|i| state.close_dialog_at(i));
        up
    }

    fn plan(a: Option<Answer>) -> Option<(DndAction, Plan)> {
        a.map(|a| (a.action, a.plan))
    }

    #[test]
    fn a_drop_given_up_is_titled_by_the_op_it_planned() {
        assert_eq!(
            give_up_title(Plan::Put(Some(DropOp::Move))),
            "Error Moving File or Folder"
        );
        assert_eq!(give_up_title(Plan::Link), "Error Creating Shortcut");
        assert_eq!(
            give_up_title(Plan::Ask(None)),
            "Error Copying File or Folder"
        );
    }

    #[test]
    fn a_shortcut_answer_shows_the_link_cursor_and_a_menu_the_ask() {
        let at = |action, plan| Answer { action, plan }.cursor()[0];
        assert_eq!(
            at(DndAction::Ask, Plan::Put(Some(DropOp::Shortcut))),
            "dnd-link"
        );
        assert_eq!(at(DndAction::Ask, Plan::Ask(Some(DropOp::Move))), "dnd-ask");
        assert_eq!(at(DndAction::Copy, Plan::Put(None)), "dnd-copy");
        assert_eq!(at(DndAction::Copy, Plan::Link), "dnd-link");
    }

    #[test]
    fn modifiers_pick_what_a_drop_on_the_desktop_does() {
        let left = |mods| plan(answer(URI_LIST, Spot::Place, true, mods, ALL));
        assert_eq!(left(NO_MODS), Some((MOVE, Plan::Put(None))));
        assert_eq!(
            left((true, false, false)),
            Some((COPY, Plan::Put(Some(DropOp::Copy))))
        );
        assert_eq!(
            left((false, true, false)),
            Some((MOVE, Plan::Put(Some(DropOp::Move))))
        );
        let shortcut = Some((ASK, Plan::Ask(Some(DropOp::Shortcut))));
        assert_eq!(left((false, false, true)), shortcut);
        assert_eq!(left((true, true, false)), shortcut);
    }

    #[test]
    fn a_zip_takes_a_copy_of_files_whatever_is_held_and_no_link() {
        for (left, mods) in [
            (true, NO_MODS),
            (true, (false, true, false)),
            (false, NO_MODS),
        ] {
            assert_eq!(
                plan(answer(URI_LIST, Spot::Zip, left, mods, ALL)),
                Some((COPY, Plan::Put(Some(DropOp::Copy)))),
                "left {left}, {mods:?}"
            );
        }
        assert_eq!(
            plan(answer(URI_LIST, Spot::Zip, true, NO_MODS, W_MOVE)),
            None
        );
        assert_eq!(plan(answer(MOZ_URL, Spot::Zip, true, NO_MODS, ALL)), None);
        assert_eq!(Spot::of(&DropTarget::Zip("/d/a.zip".into())), Spot::Zip);
    }

    #[test]
    fn a_zip_or_a_folder_holding_it_is_left_out_of_a_drop_on_the_zip() {
        let t = crate::harness::scratch().join("drop-zip-itself");
        let _ = std::fs::remove_dir_all(&t);
        let (sub, other) = (t.join("sub"), t.join("b.txt"));
        std::fs::create_dir_all(&sub).unwrap();
        let zip = sub.join("a.zip");
        std::fs::write(&zip, reprisefs::zipwrite::EMPTY_ZIP).unwrap();
        std::fs::write(&other, "b").unwrap();
        let items = [&zip, &sub, &other]
            .map(|p| Dropped::File(p.clone()))
            .to_vec();
        let (files, _) = split(items, &DropTarget::Zip(zip));
        assert_eq!(files, [DragSource::file(other)]);
    }

    #[test]
    fn the_right_button_asks_with_the_natural_default() {
        for mods in [NO_MODS, (true, false, false), (false, false, true)] {
            assert_eq!(
                plan(answer(URI_LIST, Spot::Place, false, mods, ALL)),
                Some((ASK, Plan::Ask(None)))
            );
        }
        assert_eq!(
            plan(answer(URI_LIST, Spot::Place, false, NO_MODS, W_COPY)),
            Some((COPY, Plan::Ask(None)))
        );
    }

    #[test]
    fn a_drop_the_source_does_not_allow_is_refused() {
        assert_eq!(
            answer(URI_LIST, Spot::Place, true, (false, true, false), W_COPY),
            None
        );
        assert_eq!(
            answer(URI_LIST, Spot::Place, true, (true, false, false), W_MOVE),
            None
        );
        assert_eq!(answer(URI_LIST, Spot::Place, true, NO_MODS, W_NONE), None);
        assert_eq!(
            plan(answer(URI_LIST, Spot::Place, true, NO_MODS, W_COPY)),
            Some((COPY, Plan::Put(None)))
        );
    }

    #[test]
    fn a_web_link_always_makes_a_link_file() {
        for (left, mods) in [
            (true, NO_MODS),
            (true, (false, true, false)),
            (false, NO_MODS),
        ] {
            assert_eq!(
                plan(answer(MOZ_URL, Spot::Place, left, mods, ALL)),
                Some((COPY, Plan::Link))
            );
        }
        assert_eq!(answer(MOZ_URL, Spot::Place, true, NO_MODS, W_ASK), None);
    }

    #[test]
    fn the_recycle_bin_only_moves_and_quick_launch_only_copies() {
        let at = |spot, left, mods, allowed| plan(answer(URI_LIST, spot, left, mods, allowed));
        let trash = Some((MOVE, Plan::Put(Some(DropOp::Move))));
        assert_eq!(at(Spot::Trash, true, NO_MODS, ALL), trash);
        assert_eq!(at(Spot::Trash, false, NO_MODS, ALL), trash);
        assert_eq!(at(Spot::Trash, true, (false, true, false), ALL), trash);
        assert_eq!(at(Spot::Trash, true, (true, false, false), ALL), None);
        assert_eq!(at(Spot::Trash, true, (false, false, true), ALL), None);
        assert_eq!(at(Spot::Trash, true, NO_MODS, W_COPY), None);
        let quick = Some((COPY, Plan::Put(Some(DropOp::Copy))));
        assert_eq!(at(Spot::Quick, true, NO_MODS, ALL), quick);
        assert_eq!(at(Spot::Quick, true, (false, false, true), ALL), quick);
        assert_eq!(at(Spot::Quick, true, (false, true, false), ALL), None);
        assert_eq!(at(Spot::Quick, true, NO_MODS, W_MOVE), None);
        assert_eq!(answer(MOZ_URL, Spot::Trash, true, NO_MODS, ALL), None);
        assert_eq!(answer(MOZ_URL, Spot::Quick, true, NO_MODS, ALL), None);
    }

    #[test]
    fn the_recycle_bin_refuses_its_own_items_and_a_folder_takes_them_as_a_move() {
        assert_eq!(answer(BIN_FILES, Spot::Trash, true, NO_MODS, W_MOVE), None);
        assert_eq!(answer(BIN_FILES, Spot::Trash, false, NO_MODS, W_MOVE), None);
        assert_eq!(
            plan(answer(BIN_FILES, Spot::Place, true, NO_MODS, W_MOVE)),
            Some((MOVE, Plan::Put(None)))
        );
        assert_eq!(answer(BIN_FILES, Spot::Quick, true, NO_MODS, W_MOVE), None);
    }

    #[test]
    fn a_drop_settles_only_on_an_op_the_source_allows() {
        assert_eq!(settle(Plan::Link, true, ALL), Settle::Put(DropOp::Copy));
        assert_eq!(settle(Plan::Link, true, W_MOVE), Settle::Refuse);
        assert_eq!(
            settle(Plan::Put(None), true, ALL),
            Settle::Put(DropOp::Move)
        );
        assert_eq!(
            settle(Plan::Put(None), false, ALL),
            Settle::Put(DropOp::Copy)
        );
        assert_eq!(
            settle(Plan::Put(None), false, W_MOVE),
            Settle::Put(DropOp::Move)
        );
        assert_eq!(
            settle(Plan::Put(Some(DropOp::Move)), false, ALL),
            Settle::Put(DropOp::Move)
        );
        assert_eq!(
            settle(Plan::Ask(Some(DropOp::Shortcut)), true, ALL),
            Settle::Ask(DropOp::Shortcut)
        );
        assert_eq!(
            settle(Plan::Ask(Some(DropOp::Shortcut)), true, W_MOVE | W_ASK),
            Settle::Ask(DropOp::Move)
        );
        assert_eq!(
            settle(Plan::Ask(None), false, ALL),
            Settle::Ask(DropOp::Copy)
        );
        assert_eq!(settle(Plan::Put(None), true, W_NONE), Settle::Refuse);
        assert_eq!(reported(DropOp::Shortcut), COPY);
        assert_eq!(reported(DropOp::Move), MOVE);
    }

    #[test]
    fn a_folder_on_its_own_icon_and_a_stray_link_are_left_out() {
        let dir = std::path::PathBuf::from("/home/u/Desktop/Photos");
        let items = || {
            vec![
                Dropped::File(dir.clone()),
                Dropped::File("/home/u/a.txt".into()),
                Dropped::Url {
                    url: "https://a.test/".into(),
                    title: None,
                },
            ]
        };
        let (files, links) = split(items(), &DropTarget::Folder(dir.clone()));
        assert_eq!(files, [DragSource::file("/home/u/a.txt".into())]);
        assert_eq!(links.len(), 1);
        let (files, links) = split(items(), &DropTarget::Trash);
        assert_eq!(files.len(), 2);
        assert!(links.is_empty());
    }

    #[test]
    fn a_move_that_moves_nothing_is_reported_as_a_copy() {
        assert_eq!(report(DropOp::Move, false, ALL), Some(MOVE));
        assert_eq!(report(DropOp::Move, true, ALL), Some(COPY));
        assert_eq!(report(DropOp::Move, true, W_MOVE), None);
        assert_eq!(report(DropOp::Shortcut, false, ALL), Some(COPY));
        assert_eq!(report(DropOp::Copy, false, W_MOVE), None);
    }

    #[test]
    fn a_folder_reached_through_a_link_is_still_its_own_icon() {
        let t = std::env::temp_dir().join(format!("reprise-dnddrop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("real/Photos")).unwrap();
        std::os::unix::fs::symlink(t.join("real"), t.join("link")).unwrap();
        let (files, _) = split(
            vec![Dropped::File(t.join("link/Photos"))],
            &DropTarget::Folder(t.join("real/./Photos")),
        );
        std::fs::remove_dir_all(&t).unwrap();
        assert!(files.is_empty());
    }

    #[test]
    fn a_launcher_dropped_on_its_own_icon_is_left_out() {
        let id = "editor.desktop".parse().unwrap();
        let text = "[Desktop Entry]\nType=Application\nName=E\nExec=e %f\n";
        let target = DropTarget::Launch {
            path: "/d/editor.desktop".into(),
            app: Box::new(reprisefs::apps::parse_desktop(text, &id).unwrap()),
        };
        let dropped = ["/d/editor.desktop", "/d/a.txt"].map(|p| Dropped::File(p.into()));
        let (files, _) = split(dropped.into(), &target);
        let paths: Vec<_> = files.iter().map(|f| f.path()).collect();
        assert_eq!(paths, [std::path::Path::new("/d/a.txt")]);
    }

    /// The read job sorts a drop's files against the target folder: a file reached through a
    /// link is in it, a file elsewhere is not, and the drop is in place only when all are.
    #[test]
    fn a_drop_is_sorted_against_its_folder_in_the_read_job() {
        let t = std::env::temp_dir().join(format!("reprise-dndsort-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("real")).unwrap();
        std::fs::create_dir_all(t.join("other")).unwrap();
        std::os::unix::fs::symlink(t.join("real"), t.join("link")).unwrap();
        let (inside, outside) = (t.join("link/a.txt"), t.join("other/b.txt"));
        std::fs::write(t.join("real/a.txt"), "").unwrap();
        std::fs::write(&outside, "").unwrap();
        let target = DropTarget::Desktop((0, 0).into());
        let dir = t.join("real");
        let one = sort(vec![Dropped::File(inside.clone())], &target, Some(&dir));
        assert!(one.in_place && one.same);
        assert_eq!(
            one.found.here.into_iter().collect::<Vec<_>>(),
            std::slice::from_ref(&inside)
        );
        let two = sort(
            vec![Dropped::File(inside.clone()), Dropped::File(outside)],
            &target,
            Some(&dir),
        );
        assert!(!two.in_place);
        assert_eq!(two.found.here.into_iter().collect::<Vec<_>>(), [inside]);
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn files_through_the_portal_are_only_copied() {
        let portal = read_as(ALL, Some(dropdata::FILE_TRANSFER), false);
        assert_eq!(portal, W_COPY | W_ASK);
        assert_eq!(read_as(ALL, Some(dropdata::URI_LIST), false), ALL);
        assert_eq!(
            plan(answer(URI_LIST, Spot::Place, true, NO_MODS, portal)),
            Some((COPY, Plan::Put(None)))
        );
        assert_eq!(
            settle(Plan::Put(None), true, portal),
            Settle::Put(DropOp::Copy)
        );
        assert_eq!(
            answer(URI_LIST, Spot::Place, true, (false, true, false), portal),
            None
        );
        assert_eq!(answer(URI_LIST, Spot::Trash, true, NO_MODS, portal), None);
        assert!(!menu_rows(portal).moves);
    }

    #[test]
    fn a_sandboxed_programs_uri_list_is_only_copied() {
        let uris = Some(dropdata::URI_LIST);
        let shift = (false, true, false);
        let only_move = read_as(W_MOVE, uris, true);
        assert_eq!(
            answer(URI_LIST, Spot::Place, true, NO_MODS, only_move),
            None,
            "a source allowing only a move"
        );
        let allowed = read_as(W_COPY | W_MOVE, uris, true);
        assert_eq!(allowed, W_COPY);
        assert_eq!(answer(URI_LIST, Spot::Place, true, shift, allowed), None);
        assert_eq!(answer(URI_LIST, Spot::Trash, true, NO_MODS, allowed), None);
        assert_eq!(
            settle(Plan::Put(None), true, allowed),
            Settle::Put(DropOp::Copy)
        );
        assert!(!menu_rows(allowed).moves);
    }

    #[test]
    fn menu_rows_follow_the_source() {
        assert_eq!(menu_rows(ALL), dragview::Allowed::ALL);
        assert_eq!(
            menu_rows(W_COPY),
            dragview::Allowed {
                copy: true,
                moves: false
            }
        );
    }

    #[test]
    fn a_plain_drop_moves_on_one_drive_and_copies_across() {
        assert_eq!(natural_op(true, ALL), DropOp::Move);
        assert_eq!(natural_op(false, ALL), DropOp::Copy);
        assert_eq!(natural_op(true, W_COPY), DropOp::Copy);
        assert_eq!(natural_op(false, W_MOVE), DropOp::Move);
    }

    #[test]
    fn the_cursor_names_what_the_drop_does() {
        let cursor = |links, left, mods| {
            answer(
                if links { MOZ_URL } else { URI_LIST },
                Spot::Place,
                left,
                mods,
                ALL,
            )
            .unwrap()
            .cursor()[0]
        };
        assert_eq!(cursor(false, true, NO_MODS), "dnd-move");
        assert_eq!(cursor(false, true, (true, false, false)), "dnd-copy");
        assert_eq!(cursor(false, true, (false, false, true)), "dnd-link");
        assert_eq!(cursor(false, false, NO_MODS), "dnd-ask");
        assert_eq!(cursor(true, true, NO_MODS), "dnd-link");
    }

    #[test]
    fn a_source_naming_no_actions_allows_a_copy() {
        assert_eq!(source_actions(&[]), W_COPY);
        assert_eq!(source_actions(&[NONE]), W_COPY);
        assert_eq!(source_actions(&[MOVE, ASK]), W_MOVE | W_ASK);
        assert_eq!(source_actions(&[ASK, COPY, MOVE]), ALL);
    }

    #[test]
    fn the_source_hears_again_only_when_the_mime_or_action_changes() {
        let a = |action| {
            Some(Answer {
                action,
                plan: Plan::Put(None),
            })
        };
        let uris = Some(dropdata::URI_LIST);
        assert_eq!(heard(uris, a(MOVE)), (uris, MOVE));
        assert_eq!(
            heard(
                uris,
                Some(Answer {
                    action: MOVE,
                    plan: Plan::Put(Some(DropOp::Move))
                })
            ),
            heard(uris, a(MOVE))
        );
        assert_eq!(heard(uris, None), (None, NONE));
        assert_eq!(heard(None, a(COPY)), (None, NONE));
    }

    #[test]
    fn a_drop_on_a_reprise_target_is_input_to_reprise() {
        use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
        use wayland_client::Proxy;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let files = h.map_toplevel(&mut c, "test.files", 300, 200);
        h.click_into(&mut c, files);
        let theirs = c.data_source(&[dropdata::URI_LIST], b"file:///tmp/a\r\n");
        h.roundtrip(&mut c);
        let ours: WlDataSource = (c.server)
            .object_from_protocol_id(&h.state.dh, theirs.id().protocol_id())
            .expect("the server's source");
        let source = SeatSource::new(crate::dnd::Origin::Client(ours));
        let before = h.state.turns.count();
        h.state.drop_drag_ended(&source, false);
        assert_eq!(h.state.turns.count(), before, "a drop on a program");
        h.state.drop_drag_ended(&source, true);
        assert_eq!(h.state.turns.count(), before + 1);
    }

    #[test]
    fn a_sandboxed_programs_uri_list_drops_only_documents_lent_to_it_and_its_portal_key_wins() {
        use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
        use wayland_client::{Proxy, protocol::wl_data_device_manager::DndAction as WcAction};
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        let dir = crate::harness::scratch().join("sandboxed-drop");
        std::fs::create_dir_all(&dir).unwrap();
        crate::desktopview::create(&mut h.state, dir.clone(), Default::default(), None);
        let mut c = h.connect_in_flatpak("org.example.App");
        let mut drop = |mimes: &[&str], uris: &str| {
            let theirs = c.data_source(mimes, format!("{uris}\r\n").as_bytes());
            theirs.set_actions(WcAction::Copy | WcAction::Move);
            h.roundtrip(&mut c);
            let ours: WlDataSource = (c.server)
                .object_from_protocol_id(&h.state.dh, theirs.id().protocol_id())
                .expect("the server's source");
            let source = SeatSource::new(crate::dnd::Origin::Client(ours));
            let offered = source.metadata().unwrap().mime_types;
            assert!(dropdata::sandboxed(&offered), "targets see {offered:?}");
            h.state.dnd.drops.over = None;
            c.side.source_targets.clear();
            c.side.source_ends.clear();
            over(&mut h.state, &source, (600.0, 400.0).into());
            h.roundtrip(&mut c);
            let over = h.state.dnd.drops.over.take().expect("over the desktop");
            assert!(matches!(over.target, DropTarget::Desktop(_)), "{mimes:?}");
            let targets = c.side.source_targets.clone();
            assert!(!over.allowed.contains(WlDndAction::Move), "{mimes:?}");
            if mimes == [dropdata::URI_LIST] {
                let copy = Some(Answer {
                    action: DndAction::Copy,
                    plan: Plan::Put(Some(DropOp::Copy)),
                });
                assert!(over.answer.is_some(), "the desktop takes the list");
                h.state.drop_released(
                    source,
                    Over {
                        answer: copy,
                        ..over
                    },
                    None,
                );
                let end = std::time::Instant::now() + Duration::from_secs(3);
                while c.side.source_ends.is_empty() {
                    assert!(std::time::Instant::now() < end, "the drop never ended");
                    h.run_for(5);
                    h.roundtrip(&mut c);
                }
            }
            // The box a refused list raises would take the next drop.
            close_boxes(&mut h.state);
            (targets, c.side.source_ends.clone())
        };
        let root = test_document_root();
        let exported = format!("file://{}/abc/x.png", root.display());
        let uris = Some(dropdata::URI_LIST.to_string());
        assert_eq!(
            drop(&[dropdata::URI_LIST], &exported),
            (vec![uris.clone()], vec![true]),
            "a document lent to it is taken"
        );
        assert_eq!(
            drop(
                &[dropdata::URI_LIST],
                &format!("file://{}/def/x.png", root.display())
            ),
            (vec![uris.clone()], vec![false]),
            "a document lent to another app is refused"
        );
        assert_eq!(
            drop(&[dropdata::URI_LIST], "file:///home/u/.ssh/id_ed25519"),
            (vec![uris.clone()], vec![false]),
            "a path in the sandbox is refused"
        );
        assert_eq!(
            drop(
                &[dropdata::URI_LIST],
                &format!("{exported}\r\nfile:///home/u/.ssh/id_ed25519")
            ),
            (vec![uris], vec![false]),
            "one path outside the document portal refuses the drop"
        );
        assert_eq!(
            drop(&[dropdata::FILE_TRANSFER, dropdata::URI_LIST], &exported).0,
            vec![Some(dropdata::FILE_TRANSFER.to_string())]
        );
        assert_eq!(
            drop(&[dropdata::MOZ_URL, dropdata::URI_LIST], &exported).0,
            vec![Some(dropdata::MOZ_URL.to_string())],
            "a link"
        );
        let [job] = &h.state.filejobs.jobs[..] else {
            panic!("one put: {:?}", h.state.filejobs.jobs.len());
        };
        let args: Vec<String> = (job.args.iter())
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let (desk, file) = (dir.display().to_string(), &exported["file://".len()..]);
        assert_eq!(args, ["--put", "copy", &desk, "--", file]);
    }

    #[test]
    fn a_sandboxed_programs_link_and_picture_are_taken_on_the_desktop_and_its_link_to_a_file_refused()
     {
        use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
        use wayland_client::{Proxy, protocol::wl_data_device_manager::DndAction as WcAction};
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        let dir = crate::harness::scratch().join("sandboxed-link-drop");
        std::fs::create_dir_all(&dir).unwrap();
        crate::desktopview::create(&mut h.state, dir.clone(), Default::default(), None);
        let mut c = h.connect_sandboxed();
        let mut drop = |mimes: &[&str], data: &[u8]| {
            let theirs = c.data_source(mimes, data);
            theirs.set_actions(WcAction::Copy);
            h.roundtrip(&mut c);
            let ours: WlDataSource = (c.server)
                .object_from_protocol_id(&h.state.dh, theirs.id().protocol_id())
                .expect("the server's source");
            let source = SeatSource::new(crate::dnd::Origin::Client(ours));
            c.side.source_ends.clear();
            over(&mut h.state, &source, (600.0, 400.0).into());
            h.roundtrip(&mut c);
            let over = h.state.dnd.drops.over.take().expect("over the desktop");
            assert_eq!(over.answer.map(|a| a.plan), Some(Plan::Link), "{mimes:?}");
            h.state.drop_released(source, over, None);
            let end = std::time::Instant::now() + Duration::from_secs(3);
            while c.side.source_ends.is_empty() {
                assert!(std::time::Instant::now() < end, "the drop never ended");
                h.run_for(5);
                h.roundtrip(&mut c);
            }
            let boxes = close_boxes(&mut h.state);
            (c.side.source_ends[0], boxes)
        };
        let link = &[MOZ_URL][..];
        assert_eq!(
            drop(link, b"file:///home/u/.ssh/id_ed25519\nkey"),
            (false, 1),
            "a link naming a file is refused, and a box says so"
        );
        assert_eq!(
            drop(link, b"https://a.test/\nA page"),
            (true, 0),
            "a web link is taken"
        );
        let gif = b"GIF89a\x01\0\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
        let named = "application/octet-stream;name=\"../cat.png\"";
        let picture = &[MOZ_URL, named][..];
        assert_eq!(drop(picture, gif), (true, 0), "a picture is taken");
        assert_eq!(drop(picture, &gif[..20]), (false, 1), "one cut short");
        let end = std::time::Instant::now() + Duration::from_secs(3);
        while !dir.join("cat.gif").exists() {
            assert!(std::time::Instant::now() < end, "no picture came");
            h.run_for(5);
        }
        assert_eq!(std::fs::read(dir.join("cat.gif")).unwrap(), gif);
        assert!(h.state.filejobs.jobs.is_empty(), "nothing goes to Explorer");
    }

    /// An X11 program's drag of a URI list, answering every read with `uris`.
    struct X11List {
        types: &'static [&'static str],
        uris: String,
        heard: std::sync::Mutex<Vec<&'static str>>,
    }

    impl smithay::utils::IsAlive for X11List {
        fn alive(&self) -> bool {
            true
        }
    }

    impl smithay::input::dnd::Source for X11List {
        fn metadata(&self) -> Option<smithay::input::dnd::SourceMetadata> {
            Some(smithay::input::dnd::SourceMetadata {
                mime_types: self.types.iter().map(|t| t.to_string()).collect(),
                dnd_actions: [COPY, MOVE].into_iter().collect(),
            })
        }
        fn choose_action(&self, _: DndAction) {}
        fn send(&self, _: &str, fd: OwnedFd) {
            use std::io::Write;
            let _ = std::fs::File::from(fd).write_all(self.uris.as_bytes());
        }
        fn drop_performed(&self) {}
        fn cancel(&self) {
            self.heard.lock().unwrap().push("cancel");
        }
        fn finished(&self) {
            self.heard.lock().unwrap().push("finished");
        }
    }

    /// A census that lets a cleared X11 program's drag answer a read.
    fn answering_census() -> crate::xwayland::census::Census<crate::xwayland::Asked> {
        crate::xwayland::census::Census::clearing(|clears, asked| {
            if let (true, crate::xwayland::Asked::DragRead { drag, mime, fd }) = (clears, asked) {
                drag.x11_send(&mime, fd);
            }
        })
    }

    #[test]
    fn a_download_dragged_out_of_a_browser_is_copied_to_the_desktop_unless_shift_is_held() {
        let at = |mods, allowed| {
            let answer = answer(URI_LIST, Spot::Place, true, mods, allowed);
            plan(answer.map(|a| to_browser(a, allowed)))
        };
        let shift = (false, true, false);
        let moves = Some((MOVE, Plan::Put(Some(DropOp::Move))));
        assert_eq!(at(NO_MODS, ALL), Some((COPY, Plan::Put(None))));
        assert_eq!(at(shift, ALL), moves);
        assert_eq!(at(NO_MODS, W_MOVE), Some((MOVE, Plan::Put(None))));

        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        let root = crate::harness::scratch().join("browser-drop");
        let desk = root.join("Desktop");
        std::fs::create_dir_all(&desk).unwrap();
        crate::desktopview::create(&mut h.state, desk.clone(), Default::default(), None);
        // The put a plain drop of `file` starts, by its first two arguments.
        let mut dropped = |types, file: std::path::PathBuf| {
            std::fs::write(&file, "x").unwrap();
            let list = std::sync::Arc::new(X11List {
                types,
                uris: format!("file://{}\r\n", file.display()),
                heard: Default::default(),
            });
            let census = answering_census();
            let source = SeatSource::x11(list.clone(), crate::dnd::X11Mark::Cleared, Some(census));
            over(&mut h.state, &source, (600.0, 400.0).into());
            let over = h.state.dnd.drops.over.take().expect("over the desktop");
            // With no button held a drop asks.
            assert_eq!(over.answer.map(|a| a.plan), Some(Plan::Ask(None)));
            let answer = answer(URI_LIST, Spot::Place, true, NO_MODS, ALL);
            h.state.drop_released(source, Over { answer, ..over }, None);
            h.until("the drop ends", |s| {
                s.dnd.drops.receiving.is_empty() && !list.heard.lock().unwrap().is_empty()
            });
            assert_eq!(*list.heard.lock().unwrap(), ["finished"]);
            h.run_for(50);
            let puts = std::mem::take(&mut h.state.filejobs.jobs);
            let args = |j: &crate::filejobs::Job| -> Vec<String> {
                (j.args.iter().take(2))
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect()
            };
            puts.iter().map(args).collect::<Vec<_>>()
        };
        let download = &["application/x-moz-file", URI_LIST];
        assert_eq!(dropped(download, root.join("a")), [["--put", "copy"]]);
        assert_eq!(dropped(&[URI_LIST], root.join("b")), [["--put", "move"]]);
        let none: [[&str; 2]; 0] = [];
        assert_eq!(dropped(download, desk.join("c")), none, "there already");
    }

    #[test]
    fn a_sandboxed_x11_programs_uri_list_of_host_files_is_refused_on_the_desktop() {
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        let root = crate::harness::scratch().join("sandboxed-x11-drop");
        let desk = root.join("Desktop");
        std::fs::create_dir_all(&desk).unwrap();
        crate::desktopview::create(&mut h.state, desk.clone(), Default::default(), None);
        for sandboxed in [true, false] {
            let key = root.join("id_ed25519");
            std::fs::write(&key, "key").unwrap();
            let list = std::sync::Arc::new(X11List {
                types: &[dropdata::URI_LIST],
                uris: format!("file://{}\r\n", key.display()),
                heard: Default::default(),
            });
            let mark = match sandboxed {
                true => crate::dnd::X11Mark::Held,
                false => crate::dnd::X11Mark::Cleared,
            };
            let census = answering_census();
            let source = SeatSource::x11(list.clone(), mark, Some(census));
            let marked = source.metadata().unwrap().mime_types;
            assert_eq!(
                marked.iter().any(|m| m == dropdata::SANDBOXED),
                sandboxed,
                "{marked:?}"
            );
            over(&mut h.state, &source, (600.0, 400.0).into());
            let over = h.state.dnd.drops.over.take().expect("over the desktop");
            assert!(over.answer.is_some(), "the desktop takes a URI list");
            let plain = Some(Answer {
                action: MOVE,
                plan: Plan::Put(None),
            });
            h.state.drop_released(
                source,
                Over {
                    answer: plain,
                    ..over
                },
                None,
            );
            h.until("the drop ends", |_| !list.heard.lock().unwrap().is_empty());
            if sandboxed {
                assert_eq!(*list.heard.lock().unwrap(), ["cancel"]);
                assert_eq!(close_boxes(&mut h.state), 1);
                assert!(h.state.filejobs.jobs.is_empty(), "nothing goes to Explorer");
            } else {
                assert_eq!(*list.heard.lock().unwrap(), ["finished"]);
                // The source hears the drop end before the move goes to Explorer.
                h.until("a host X11 program's file is put on the desktop", |s| {
                    !s.filejobs.jobs.is_empty()
                });
                let args: Vec<String> = (h.state.filejobs.jobs[0].args.iter())
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect();
                let (desk, key) = (desk.display().to_string(), key.display().to_string());
                assert_eq!(args, ["--put", "move", &desk, "--", &key]);
            }
        }
    }

    /// An X11 browser's drag of a picture, or a compressed folder's. As XWayland's window reads
    /// it: a read closes the one open before it, and each answer, some time later and in the
    /// order asked, goes to the read open by then.
    struct X11Picture {
        offers: Vec<(&'static str, &'static [u8])>,
        asked: std::sync::Mutex<Vec<(std::time::Instant, String)>>,
        open: std::sync::Mutex<Option<OwnedFd>>,
        ended: std::sync::Mutex<Option<bool>>,
    }

    impl X11Picture {
        fn answer(&self) {
            use std::io::Write;
            let mut asked = self.asked.lock().unwrap();
            if !(asked.first()).is_some_and(|(at, _)| at.elapsed() > Duration::from_millis(50)) {
                return;
            }
            let (_, mime) = asked.remove(0);
            let offer = self.offers.iter().find(|(m, _)| *m == mime);
            if let (Some((_, data)), Some(fd)) = (offer, self.open.lock().unwrap().take()) {
                let _ = std::fs::File::from(fd).write_all(data);
            }
        }
    }

    impl smithay::utils::IsAlive for X11Picture {
        fn alive(&self) -> bool {
            true
        }
    }

    impl smithay::input::dnd::Source for X11Picture {
        fn metadata(&self) -> Option<smithay::input::dnd::SourceMetadata> {
            Some(smithay::input::dnd::SourceMetadata {
                mime_types: self.offers.iter().map(|(m, _)| m.to_string()).collect(),
                dnd_actions: [DndAction::Copy].into_iter().collect(),
            })
        }
        fn choose_action(&self, _: DndAction) {}
        fn send(&self, mime: &str, fd: OwnedFd) {
            let at = std::time::Instant::now();
            self.asked.lock().unwrap().push((at, mime.to_string()));
            *self.open.lock().unwrap() = Some(fd);
        }
        fn drop_performed(&self) {}
        fn cancel(&self) {
            *self.ended.lock().unwrap() = Some(false);
        }
        fn finished(&self) {
            *self.ended.lock().unwrap() = Some(true);
        }
    }

    #[test]
    fn an_x11_browsers_picture_a_local_files_link_and_a_failed_copy_out_of_a_zip() {
        const GIF: &[u8] = b"GIF89a\x01\0\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        let dir = crate::harness::scratch().join("x11-picture-drop");
        std::fs::create_dir_all(&dir).unwrap();
        crate::desktopview::create(&mut h.state, dir.clone(), Default::default(), None);
        let mut drop = |mark, offers: &[(&'static str, &'static [u8])]| {
            let theirs = std::sync::Arc::new(X11Picture {
                offers: offers.to_vec(),
                asked: Default::default(),
                open: Default::default(),
                ended: Default::default(),
            });
            let census = answering_census();
            let source = SeatSource::x11(theirs.clone(), mark, Some(census));
            over(&mut h.state, &source, (600.0, 400.0).into());
            let over = h.state.dnd.drops.over.take().expect("over the desktop");
            h.state.drop_released(source, over, None);
            h.until("the drop ends", |_| {
                theirs.answer();
                theirs.ended.lock().unwrap().is_some()
            });
            let taken = theirs.ended.lock().unwrap().expect("ended");
            (taken, close_boxes(&mut h.state))
        };
        let came = |name: &str| {
            let end = std::time::Instant::now() + Duration::from_secs(3);
            while !dir.join(name).exists() {
                assert!(std::time::Instant::now() < end, "no picture {name}");
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), GIF);
        };
        let (host, boxed) = (crate::dnd::X11Mark::Cleared, crate::dnd::X11Mark::Held);
        let web: (_, &[u8]) = (MOZ_URL, b"https://a.test/cat.gif\ncat.gif");
        assert_eq!(drop(host, &[web, ("image/gif", GIF)]), (true, 0));
        came("cat.gif");
        let local: (_, &[u8]) = (MOZ_URL, b"file:///home/u/dog.gif\ndog.gif");
        assert_eq!(
            drop(boxed, &[local, ("image/gif", GIF)]),
            (true, 0),
            "the picture of a file a sandboxed browser may not name"
        );
        came("Picture.gif");
        assert_eq!(
            drop(boxed, &[local, ("image/gif", &GIF[..20])]),
            (false, 1),
            "never the file once the picture is cut short"
        );
        assert_eq!(drop(host, &[local, ("image/gif", GIF)]), (true, 0));
        assert_eq!(
            drop(host, &[(dropdata::URI_LIST, b""), (dropdata::STAGED, b"")]),
            (false, 0),
            "Explorer says itself why a copy out of a zip brought nothing"
        );
        assert_eq!(drop(host, &[(dropdata::URI_LIST, b"")]), (false, 1));
        h.until("the local file goes to Explorer", |s| {
            !s.filejobs.jobs.is_empty()
        });
        let args = &h.state.filejobs.jobs[0].args;
        assert_eq!(args.last().unwrap(), "/home/u/dog.gif");
        assert!(!dir.join("dog.gif").exists(), "no picture written anew");
    }

    #[test]
    fn a_sandboxed_programs_list_of_web_addresses_alone_is_taken() {
        let mark = dropdata::Mark::of(&[dropdata::SANDBOXED]);
        assert!(mark.sandboxed());
        let read = |list: &[u8]| items(dropdata::URI_LIST, list, &mark).map(|items| items.len());
        assert_eq!(read(b"https://a.test/\r\nhttps://b.test/\r\n").unwrap(), 2);
        assert!(read(b"https://a.test/\r\nfile:///etc/passwd\r\n").is_err());
        assert!(read(b"").is_err(), "an empty list");
    }

    #[test]
    fn an_x11_drag_counts_as_a_host_drag_only_from_a_focused_host_window() {
        use crate::dnd::x11_drag_sandboxed;
        assert!(!x11_drag_sandboxed(Some(Ok(None))), "host X11 window");
        assert!(x11_drag_sandboxed(Some(Ok(Some("org.example.App".into())))));
        assert!(x11_drag_sandboxed(Some(Err(()))), "its X client unknown");
        assert!(x11_drag_sandboxed(None), "no X11 window has focus");
    }

    #[test]
    fn a_sandboxed_programs_link_drops_its_text_in_a_dialog_field() {
        use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
        use wayland_client::{Proxy, protocol::wl_data_device_manager::DndAction as WcAction};
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        h.pointer_to(500.0, 400.0);
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        let mut c = h.connect_sandboxed();
        let theirs = c.data_source(&[dropdata::URI_LIST, "text/plain"], b"https://a.test/");
        theirs.set_actions(WcAction::Copy);
        h.roundtrip(&mut c);
        let ours: WlDataSource = (c.server)
            .object_from_protocol_id(&h.state.dh, theirs.id().protocol_id())
            .expect("the server's source");
        let source = SeatSource::new(crate::dnd::Origin::Client(ours));
        let v = &h.state.dialogs.views[0];
        let r = v.dialog.field_rect().expect("the Run field");
        let at = (
            (v.x + r.x + r.width / 2) as f64,
            (v.y + r.y + r.height / 2) as f64,
        );
        assert!(
            over(&mut h.state, &source, at.into()).is_some(),
            "the field takes it"
        );
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.source_targets,
            [Some(dropdata::URI_LIST.to_string())]
        );
        assert!(h.state.field_drag_ended(&source, true));
        let text = |h: &crate::harness::Harness| {
            let d = &h.state.dialogs.views[0].dialog;
            d.field_edit().expect("the Run field").text().to_string()
        };
        let end = std::time::Instant::now() + Duration::from_secs(3);
        while text(&h).is_empty() {
            assert!(std::time::Instant::now() < end, "the text never landed");
            h.roundtrip(&mut c);
            h.run_for(5);
        }
        assert_eq!(text(&h), "https://a.test/");
    }

    #[test]
    fn a_sandboxed_programs_list_of_sandbox_paths_drops_its_text_in_a_dialog_field() {
        use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
        use wayland_client::{Proxy, protocol::wl_data_device_manager::DndAction as WcAction};
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        h.pointer_to(500.0, 400.0);
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        let mut c = h.connect_sandboxed();
        let path = b"file:///home/u/notes.txt";
        let theirs = c.data_source(&[dropdata::URI_LIST, "text/plain"], path);
        theirs.set_actions(WcAction::Copy);
        h.roundtrip(&mut c);
        let ours: WlDataSource = (c.server)
            .object_from_protocol_id(&h.state.dh, theirs.id().protocol_id())
            .expect("the server's source");
        let source = SeatSource::new(crate::dnd::Origin::Client(ours));
        let v = &h.state.dialogs.views[0];
        let r = v.dialog.field_rect().expect("the Run field");
        let at = (
            (v.x + r.x + r.width / 2) as f64,
            (v.y + r.y + r.height / 2) as f64,
        );
        assert!(over(&mut h.state, &source, at.into()).is_some());
        h.roundtrip(&mut c);
        assert!(h.state.field_drag_ended(&source, true));
        let text = |h: &crate::harness::Harness| {
            let d = &h.state.dialogs.views[0].dialog;
            d.field_edit().expect("the Run field").text().to_string()
        };
        let end = std::time::Instant::now() + Duration::from_secs(3);
        while c.side.source_ends.is_empty() {
            assert!(std::time::Instant::now() < end, "the drop never ended");
            h.roundtrip(&mut c);
            h.run_for(5);
        }
        assert_eq!(c.side.source_ends, [true], "the text is taken");
        assert_eq!(text(&h), "file:///home/u/notes.txt");
    }

    /// A drag source that takes the drop's pipe and never writes, as a drop onto a folder on a
    /// mount that stopped answering never sorts. Dropping the pipes ends the read. It offers a
    /// URI list, and the staged mark when `staged`.
    #[derive(Default)]
    struct Stall {
        pipes: std::sync::Mutex<Vec<OwnedFd>>,
        cancelled: std::sync::atomic::AtomicBool,
        staged: bool,
    }

    impl IsAlive for Stall {
        fn alive(&self) -> bool {
            true
        }
    }

    impl Source for Stall {
        fn metadata(&self) -> Option<smithay::input::dnd::SourceMetadata> {
            let mut mime_types = vec![dropdata::URI_LIST.to_string()];
            if self.staged {
                mime_types.push(dropdata::STAGED.into());
            }
            Some(smithay::input::dnd::SourceMetadata {
                mime_types,
                dnd_actions: [DndAction::Move].into_iter().collect(),
            })
        }
        fn choose_action(&self, _: DndAction) {}
        fn send(&self, _: &str, fd: OwnedFd) {
            self.pipes.lock().unwrap().push(fd);
        }
        fn drop_performed(&self) {}
        fn cancel(&self) {
            (self.cancelled).store(true, std::sync::atomic::Ordering::Release);
        }
        fn finished(&self) {}
    }

    #[test]
    fn a_drop_whose_data_has_not_landed_by_its_deadline_is_refused_with_an_error_box() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.fsjobs.deadline = Some(Duration::from_millis(100));
        crate::fsjobs::setup(&mut h.state);
        let stall = std::sync::Arc::new(Stall::default());
        let source = SeatSource::new(crate::dnd::Origin::Own(stall.clone()));
        let over = Over {
            target: DropTarget::Folder("/srv/share".into()),
            mime: Some(dropdata::URI_LIST),
            answer: Some(Answer {
                action: DndAction::Move,
                plan: Plan::Put(Some(DropOp::Move)),
            }),
            allowed: W_MOVE,
        };
        h.state.drop_released(source, over, None);
        let titles = |h: &crate::harness::Harness| -> Vec<String> {
            (h.state.dialogs.views.iter())
                .map(|v| v.dialog.title.clone())
                .collect()
        };
        let end = std::time::Instant::now() + Duration::from_secs(3);
        while titles(&h).is_empty() {
            assert!(
                std::time::Instant::now() < end,
                "timed out waiting for the give-up"
            );
            h.run_for(5);
        }
        assert_eq!(titles(&h), ["Error Moving File or Folder"]);
        assert!(
            stall.cancelled.load(std::sync::atomic::Ordering::Acquire),
            "the source hears the drop is refused"
        );
        assert!(h.state.dnd.drops.receiving.is_empty());
        stall.pipes.lock().unwrap().clear();
        h.run_for(100);
        assert_eq!(
            titles(&h),
            ["Error Moving File or Folder"],
            "the read ending later changes nothing"
        );
    }

    /// Drags `text` from a new client onto the Run box's field and drops it there.
    fn drop_text_on_the_run_box(
        h: &mut crate::harness::Harness,
        text: &[u8],
    ) -> crate::harness::TestClient {
        use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
        use wayland_client::{Proxy, protocol::wl_data_device_manager::DndAction as WcAction};
        h.pointer_to(500.0, 400.0);
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        let mut c = h.connect();
        let theirs = c.data_source(&["text/plain"], text);
        theirs.set_actions(WcAction::Copy);
        h.roundtrip(&mut c);
        let ours: WlDataSource = (c.server)
            .object_from_protocol_id(&h.state.dh, theirs.id().protocol_id())
            .expect("the server's source");
        let source = SeatSource::new(crate::dnd::Origin::Client(ours));
        let v = &h.state.dialogs.views[0];
        let r = v.dialog.field_rect().expect("the Run field");
        let at = (
            (v.x + r.x + r.width / 2) as f64,
            (v.y + r.y + r.height / 2) as f64,
        );
        assert!(over(&mut h.state, &source, at.into()).is_some());
        h.roundtrip(&mut c);
        assert!(h.state.field_drag_ended(&source, true));
        c
    }

    fn run_box_text(h: &crate::harness::Harness) -> String {
        let d = &h.state.dialogs.views[0].dialog;
        d.field_edit().expect("the Run field").text().to_string()
    }

    #[test]
    fn a_staged_read_and_a_field_read_wait_for_a_drop_thread_while_every_one_is_held() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        h.state.fsjobs.hold_drop_threads(true);
        let stall = std::sync::Arc::new(Stall {
            staged: true,
            ..Default::default()
        });
        let source = SeatSource::new(crate::dnd::Origin::Own(stall.clone()));
        let over = Over {
            target: DropTarget::Folder("/srv/share".into()),
            mime: Some(dropdata::URI_LIST),
            answer: Some(Answer {
                action: DndAction::Move,
                plan: Plan::Put(Some(DropOp::Move)),
            }),
            allowed: W_MOVE,
        };
        h.state.drop_released(source, over, None);
        assert_eq!(h.state.fsjobs.drops_waiting(), 1, "the staged read waits");

        let mut c = drop_text_on_the_run_box(&mut h, b"notepad");
        h.until("the field read to queue", |s| s.fsjobs.drops_waiting() == 2);
        assert_eq!(run_box_text(&h), "", "nothing read yet");

        h.state.fsjobs.hold_drop_threads(false);
        let end = std::time::Instant::now() + Duration::from_secs(3);
        while c.side.source_ends.is_empty() {
            assert!(std::time::Instant::now() < end, "the drop never ended");
            h.roundtrip(&mut c);
            h.run_for(5);
        }
        assert_eq!(run_box_text(&h), "notepad");
        assert_eq!(c.side.source_ends, [true], "the text is taken");
        stall.pipes.lock().unwrap().clear();
        h.until("the drop reads to end", |s| s.fsjobs.drops_idle());
    }

    #[test]
    fn a_staged_read_waiting_for_a_thread_leaves_the_queue_when_its_drop_is_given_up() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        h.state.fsjobs.hold_drop_threads(true);
        let stall = std::sync::Arc::new(Stall {
            staged: true,
            ..Default::default()
        });
        let source = SeatSource::new(crate::dnd::Origin::Own(stall.clone()));
        let over = Over {
            target: DropTarget::Folder("/srv/share".into()),
            mime: Some(dropdata::URI_LIST),
            answer: Some(Answer {
                action: DndAction::Move,
                plan: Plan::Put(Some(DropOp::Move)),
            }),
            allowed: W_MOVE,
        };
        h.state.drop_released(source, over, None);
        assert_eq!(h.state.fsjobs.drops_waiting(), 1, "the staged read waits");
        let id = h.state.dnd.drops.receiving[0].id;
        h.state.drop_gave_up(id);
        assert_eq!(h.state.fsjobs.drops_waiting(), 0, "it left the queue");
        h.state.fsjobs.hold_drop_threads(false);
        h.run_for(50);
        assert!(h.state.fsjobs.drops_idle(), "no thread reads for it");
    }

    #[test]
    fn a_field_read_waiting_for_a_thread_past_its_limit_is_refused_and_the_field_gets_nothing() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        h.state.fsjobs.drop_wait = Some(Duration::from_millis(100));
        h.state.fsjobs.hold_drop_threads(true);
        let mut c = drop_text_on_the_run_box(&mut h, b"notepad");
        let end = std::time::Instant::now() + Duration::from_secs(3);
        while c.side.source_ends.is_empty() {
            assert!(std::time::Instant::now() < end, "the drop never ended");
            h.roundtrip(&mut c);
            h.run_for(5);
        }
        assert_eq!(c.side.source_ends, [false], "the source hears a refusal");
        assert_eq!(h.state.fsjobs.drops_waiting(), 0, "it left the queue");
        h.state.fsjobs.hold_drop_threads(false);
        h.run_for(100);
        h.roundtrip(&mut c);
        assert_eq!(run_box_text(&h), "", "the field gets nothing");
        assert_eq!(c.side.source_ends, [false], "answered once");
        assert!(h.state.fsjobs.drops_idle());
    }
}
