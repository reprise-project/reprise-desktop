//! Dragging files out of the file manager and dropping files and links into it,
//! all through the seat's drag and drop: a drag inside one window,
//! between two, and to or from any other program take the same path.

use crate::commands::Command;
use crate::fileops::AtClick;
use crate::place::Place;
use crate::window::Popup;
use crate::{BTN_LEFT, DRAG_SLOP, Explorer};
use repriseapp::listjob::Job;
use repriseapp::{
    Accept, Actions, Ctx, DragAction, DragOut, DropId, DropKind, Dropped, Offered, Staged, Uri,
};
use repriseapp::{Reply, fielddrop};
use reprisefs::deadline::Gate;
use reprisefs::extract::ArchiveEvent;
use reprisefs::ops::{DropOp, Target as PutTarget};
use reprisefs::undo::{ItemId, Undoable, item_id};
use reprisekit::controls::addressbar;
use reprisekit::controls::breadcrumb;
use reprisekit::controls::iconview::{self, Ghost};
use reprisekit::controls::shellview::{self, Mode};
use reprisekit::controls::treeview;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::selection::Mods;
use reprisekit::tr;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const THRESHOLD: i32 = DRAG_SLOP;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    ViewEntry(usize),
    TreeRow(usize),
    /// The Folders tree's Recycle Bin node, by its row: what lands there is deleted.
    TreeBin(usize),
    /// A breadcrumb segment, by its crumb's index.
    Crumb(usize),
    /// A tab in the strip, by its index.
    Tab(usize),
    /// A view entry that is a launcher whose command takes files: what lands there opens in it.
    Launcher(usize),
    Background,
}

pub struct Drag {
    pub button: u32,
    pub origin: (i32, i32),
    pub started: bool,
    pub items: Vec<usize>,
    pub paths: Vec<PathBuf>,
    /// The item pressed. The release acts on it by path: a listing that landed since gave the
    /// rows other numbers.
    pub pressed: PathBuf,
    pub pending_click: Option<Mods>,
    /// The tab the drag started in ([`crate::tabs::TabState::id`]), whose listing `items` index;
    /// None once another tab opened. `image` stands from then on, or once no item is listed.
    pub tab: Option<u64>,
    /// The image last drawn, which stands once another tab opens under the drag.
    pub image: Option<(Canvas, (i32, i32))>,
}

pub struct Incoming {
    pub offered: Offered,
    pub own: bool,
    pub paths: Option<Rc<[PathBuf]>>,
    pub at: (i32, i32),
}

impl Incoming {
    /// The drag names files a compressed folder is still copying out.
    fn out_of_a_zip(&self) -> bool {
        (self.paths.iter().flat_map(|p| p.iter())).any(|p| reprisefs::archive::is_copy(p))
    }
}

/// Where a drop goes, picked when it landed ([`Explorer::drag_landed`]), with what its drag
/// offered, since another drag can come over the window before its data arrives.
pub struct Landed {
    pub on: LandedOn,
    pub link: bool,
    /// This program's drag, or another window's out of a compressed folder, which both say why
    /// they brought nothing.
    pub own: bool,
}

pub enum LandedOn {
    /// With where it led then, as the data can take long to come.
    Folder(PathBuf, AtClick),
    /// The address field, at this byte of its text.
    Address(usize),
    /// The Recycle Bin, which takes the files as Delete sends them.
    Bin,
    /// A launcher, its `.desktop` file at `path`, whose program opens the files.
    App { path: PathBuf, app: Box<reprisefs::apps::AppEntry> },
}

/// How long a drop menu waits for the keyboard (the raise it asked for, or its grab) before the
/// pointer staying off the window closes it.
pub(crate) const DROP_MENU_GRACE: std::time::Duration = std::time::Duration::from_secs(1);

/// How long a drag rests on a closed tab before the tab opens, or on a collapsed Folders node
/// before it expands.
pub(crate) const TAB_OPENS_AFTER: std::time::Duration = std::time::Duration::from_millis(500);

/// How long a drag rests near an end of the view or the tree before that scrolls, and between its
/// rows from then on.
pub(crate) const SCROLLS_AFTER: Duration = Duration::from_millis(300);
const SCROLLS_EVERY: Duration = Duration::from_millis(100);

/// What scrolls under a drag that rests near its end, and which way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropEdge {
    View(i32),
    Tree(i32),
}

/// What opens under a drag that rests on it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Rest {
    /// A closed tab, by its [`crate::tabs::TabState::id`].
    Tab(u64),
    /// A collapsed Folders node with folders under it.
    Node(crate::foldertree::NodeRef),
}

pub struct PendingDrop {
    pub paths: Vec<PathBuf>,
    pub links: Vec<Uri>,
    pub dir: PathBuf,
    pub target: AtClick,
    pub source: Actions,
}

pub fn drop_kind(offered: Offered) -> Option<DropKind> {
    (offered.files || offered.link).then_some(DropKind::Web)
}

/// A drop on the Recycle Bin moves files into it; a browser's link has no file to delete.
pub fn bin_accept(offered: Offered) -> Option<Accept> {
    let move_ = Actions { copy: false, move_: true, ask: false };
    (offered.files && !offered.link).then_some(Accept {
        kind: DropKind::Uris,
        actions: move_,
        preferred: Some(DragAction::Move),
        in_place: false,
    })
}

/// A launcher opens copies of files, and takes no web link.
pub fn launcher_accept(offered: Offered) -> Option<Accept> {
    let copy = Actions { copy: true, move_: false, ask: false };
    (offered.files && !offered.link).then_some(Accept {
        kind: DropKind::Uris,
        actions: copy,
        preferred: Some(DragAction::Copy),
        in_place: false,
    })
}

pub fn accept_for(offered: Offered, paths: Option<&[PathBuf]>, facts: Facts) -> Accept {
    let copy = Actions { copy: true, move_: false, ask: false };
    let actions = match paths {
        _ if offered.link => copy,
        Some([]) => copy,
        Some(_) => Actions::ALL,
        None => Actions { ask: true, ..copy },
    };
    let moves = actions.move_ && facts.on_device;
    Accept {
        kind: DropKind::Web,
        actions,
        preferred: Some(if moves { DragAction::Move } else { DragAction::Copy }),
        in_place: facts.in_place,
    }
}

pub fn all_on_device(paths: &[PathBuf], dir: &Path) -> bool {
    !paths.is_empty() && paths.iter().all(|p| reprisefs::ops::same_device(p, dir))
}

pub fn lands_in_place(paths: &[PathBuf], dir: &Path) -> bool {
    !paths.is_empty() && paths.iter().all(|p| reprisefs::ops::same_folder(p, dir))
}

/// [`lands_in_place`] by the names alone, for a drop whose [`Facts`] have not answered: the
/// listing's paths and the folder's share their spelling.
pub fn named_in_place(paths: &[PathBuf], dir: &Path) -> bool {
    !paths.is_empty() && paths.iter().all(|p| p.parent() == Some(dir))
}

/// What a drag's files are to the folder under the pointer. Both stat the files and the folder, so
/// they are read on a listing thread; unknown (a mount not answering) is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// Every file sits on the folder's file system.
    pub on_device: bool,
    pub in_place: bool,
}

/// The most [`Facts`] reads a drag keeps out at once: a drag over dead mounts holds this many
/// threads, and a later folder answers once one of them lands.
const FACTS_OUT: usize = 2;

/// [`Facts`] for one folder a drag asked about, or the read still out.
pub struct FactsRead {
    paths: Vec<PathBuf>,
    dir: PathBuf,
    read: Result<Facts, Job<Facts>>,
}

pub fn ask_default(shortcut: bool, on_device: bool) -> DropOp {
    if shortcut {
        DropOp::Shortcut
    } else if on_device {
        DropOp::Move
    } else {
        DropOp::Copy
    }
}

pub fn answer_for(op: DropOp, source: Actions) -> Option<DragAction> {
    let want = match op {
        DropOp::Move => DragAction::Move,
        DropOp::Copy | DropOp::Shortcut => DragAction::Copy,
    };
    let other = match want {
        DragAction::Copy => DragAction::Move,
        _ => DragAction::Copy,
    };
    if source.has(want) {
        Some(want)
    } else if op == DropOp::Shortcut && source.has(other) {
        Some(other)
    } else {
        None
    }
}

/// The files of `data`, and the web links and pictures it brings.
pub fn split_drop(data: Dropped) -> (Vec<PathBuf>, Vec<Uri>) {
    match data {
        Dropped::Files(p) => (p, Vec::new()),
        Dropped::Uris(items) => {
            let mut paths = Vec::new();
            let mut links = Vec::new();
            for it in items {
                match it {
                    Uri::File(p) => paths.push(p),
                    web => links.push(web),
                }
            }
            (paths, links)
        }
        Dropped::Text(_) => (Vec::new(), Vec::new()),
    }
}

/// The files [`write_links`] made, each with its id, and the first error.
type Written = (Vec<(PathBuf, Option<ItemId>)>, Result<(), String>);

/// Writes a link file for each web link of `links` and a file for each picture into `to`, none
/// over a file there. A failure leaves the rest to be written.
pub fn write_links(links: &[Uri], to: &PutTarget) -> Written {
    let (mut files, mut failed) = (Vec::new(), None);
    for link in links {
        let (name, made) = match link {
            Uri::File(_) => continue,
            Uri::Picture { name, bytes } => {
                let made = to.make(|dir| reprisefs::dragpicture::save(dir, name, bytes));
                (name.clone(), made)
            }
            Uri::Url { url, title } => {
                let label = reprisefs::dropdata::link_name(url, title.as_deref());
                let Some(text) = reprisefs::apps::link_text(&label, url) else {
                    continue;
                };
                let made = to.make(|dir| reprisefs::apps::write_link(dir, &label, &text));
                (format!("{label}.desktop"), made)
            }
        };
        match made {
            Ok(path) => {
                let id = item_id(&path);
                files.push((path, id));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                failed.get_or_insert(tr!(
                    "drag-write-links-cannot-create-name-every-name-is",
                    name = name
                ));
            }
            Err(e) => {
                failed.get_or_insert(match link {
                    Uri::Picture { .. } => DropOp::Copy.failure(&name, &e.into()).1,
                    _ => {
                        let why = reprisekit::ioerr::why(&e);
                        reprisekit::kit_tr!("cannot-create", name = name, why = why)
                    }
                });
            }
        }
    }
    (files, failed.map_or(Ok(()), Err))
}

/// The most bytes a drag out of a compressed folder copies out; more takes Copy To Folder... or
/// Extract All..., whose progress dialogs show how far they are.
pub(crate) const DRAG_MOST: u64 = 1 << 30;

/// How long a closed window stays for a drag whose copies are out, waiting for the drag to end.
const DRAG_HOLD: Duration = repriseapp::CLOSE_WAIT;

/// A drag out of a compressed folder ([`Explorer::stage_drag`]): its entries copying out into
/// `scratch` from the drag's start, until the drag ends without a drop or the copies are out
/// and a target took them. Dropped with copies out and no refused drop, it hands them over.
pub(crate) struct DragCopy {
    job: reprisefs::extract::ArchiveJob,
    staged: Staged,
    scratch: reprisefs::archive::Scratch,
    archive: PathBuf,
    /// The box about the links the copies leave out, for a drop that took them.
    links_left: Option<(String, String)>,
    landed: bool,
    failed: Option<String>,
    /// Whether the copies came out, once the job ended.
    out: Option<bool>,
    came_out: Option<Instant>,
}

impl DragCopy {
    /// Whether a closed window waits for it: until [`DRAG_HOLD`] after its copies came out, as a
    /// target may never say it finished with the drop.
    pub(crate) fn holds(&self) -> bool {
        self.came_out.is_none_or(|t| t.elapsed() < DRAG_HOLD)
    }
}

impl Drop for DragCopy {
    fn drop(&mut self) {
        // Its target may read the copies at any later time, as a mail attachment does.
        if self.out == Some(true) && self.staged.ended() != Some(false) {
            self.scratch.clone().hand_over();
        }
    }
}

impl Explorer {
    /// The selection change is held back when the press lands on an entry that is already selected
    /// and arms a drag of the selection as it stands, so dragging one of several carries all of
    /// them, and only a release that never became a drag applies the click: collapsing a
    /// multi-selection to the one pressed, or toggling it out under Ctrl. A press that arms no drag
    /// (a read-only place) and a press outside the selection select (or Ctrl-add) at once.
    pub(crate) fn press_entry(
        &mut self,
        i: usize,
        at: (i32, i32),
        time: u32,
        mods: repriseapp::Mods,
        cell: Option<Rect>,
        ctx: &mut Ctx,
    ) -> Reply {
        let (x, y) = at;
        let click = Mods { ctrl: mods.ctrl, shift: mods.shift };
        let Some(path) = self.items.get(i).map(|it| it.path.clone()) else {
            return Reply::none();
        };
        let single = self.folders.single_click;
        let at = ctx.theme.metrics.click(x, y, time);
        let double = self.clicks.press(path.clone(), at);
        if double && !single {
            self.sv.selection.set_only(Some(i));
            return self.open_selected(ctx);
        }
        self.click_open = (single && click == Mods::default()).then_some(path);
        let held_back = self.sv.selection.set.contains(&i);
        if !held_back {
            self.sv.selection.click(i, click);
        }
        let armed = match cell {
            Some(_) => self.arm_drag(i, BTN_LEFT, x, y),
            None => None,
        };
        match armed {
            Some(d) => d.pending_click = held_back.then_some(click),
            None if held_back => self.sv.selection.click(i, click),
            None => {}
        }
        self.refresh_chrome(ctx);
        Reply::redraw()
    }

    /// A read-only place arms nothing but a compressed folder, whose entries copy out, and the
    /// Recycle Bin, whose items move out as a Restore into the folder they land in: the drives
    /// under Computer are not files to move, and every operation behind a drop
    /// ([`Explorer::put_all`]) refuses them anyway. The Desktop's rows stay behind for the same
    /// reason. Returns the drag it armed.
    pub(crate) fn arm_drag(&mut self, i: usize, button: u32, x: i32, y: i32) -> Option<&mut Drag> {
        if self.place.read_only() && !matches!(self.place, Place::Archive(..) | Place::RecycleBin) {
            return None;
        }
        let items: Vec<usize> = self.sv.selection.set.iter().copied().collect();
        let items = if items.contains(&i) { items } else { vec![i] };
        let items: Vec<usize> =
            (items.into_iter()).filter(|&i| self.shell_row(i).is_none()).collect();
        let paths: Vec<PathBuf> =
            items.iter().filter_map(|&i| self.items.get(i).map(|it| it.path.clone())).collect();
        if paths.is_empty() {
            return None;
        }
        let pressed = self.items.get(i)?.path.clone();
        Some(self.drag.insert(Drag {
            button,
            origin: (x, y),
            started: false,
            items,
            paths,
            pressed,
            pending_click: None,
            tab: self.tabs.current().map(|t| t.id),
            image: None,
        }))
    }

    pub(crate) fn drag_motion(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
        let Some(d) = self.drag.as_ref().filter(|d| !d.started) else {
            return Reply::none();
        };
        let (ox, oy) = d.origin;
        if (x - ox).abs() < THRESHOLD && (y - oy).abs() < THRESHOLD {
            return Reply::none();
        }
        let paths = d.paths.clone();
        let (paths, staged) = match &self.place {
            Place::Archive(..) => match self.stage_drag(&paths, ctx) {
                Ok((paths, staged)) => (paths, Some(staged)),
                Err(reply) => {
                    self.drag = None;
                    return *reply;
                }
            },
            _ => (paths, None),
        };
        let (image, grab) =
            self.drag_image(ctx, self.drawn_scale).unwrap_or_else(|| (Canvas::new(0, 0), (0, 0)));
        self.click_open = None;
        let d = self.drag.as_mut().expect("still armed");
        d.started = true;
        d.paths = paths.clone();
        self.dragged = paths.clone();
        Reply::start_drag(DragOut {
            paths,
            image,
            grab,
            staged,
            moves_only: self.place == Place::RecycleBin,
        })
    }

    /// A drag out of a compressed folder: the entries at `items` start copying out into a fresh
    /// scratch folder, and the drag names their copies there ([`Explorer::poll_drag_copies`]).
    /// Entries past [`DRAG_MOST`] are refused on the copy, which says so in a box.
    fn stage_drag(
        &mut self,
        items: &[PathBuf],
        ctx: &mut Ctx,
    ) -> Result<(Vec<PathBuf>, Staged), Box<Reply>> {
        let picks = (self.archive_picks(items)).ok_or_else(|| Box::new(Reply::none()))?;
        let scratch = match reprisefs::archive::Scratch::new(&self.archives.store(&picks.archive)) {
            Ok(s) => s,
            Err(e) => {
                let why = reprisekit::ioerr::why_ended(&e);
                return Err(Box::new(self.copy_out_failed(&picks.archive, why, ctx)));
            }
        };
        let paths = (picks.picked.iter())
            .filter_map(|p| Some(scratch.path().join(p.file_name()?)))
            .collect();
        let staged = Staged::new(ctx.wake.waking());
        let crate::extracting::Picks { archive, picked, links } = picks;
        let to = (scratch.clone(), None);
        let most = Some(self.drag_most);
        let from = (archive.clone(), self.archives.clone());
        let job = reprisefs::archive::copy_job(from, picked, to, most, ctx.wake.waking());
        self.drag_copies.push(DragCopy {
            job,
            staged: staged.clone(),
            scratch,
            links_left: reprisefs::archive::links_left(&archive, links),
            archive,
            landed: false,
            failed: None,
            out: None,
            came_out: None,
        });
        Ok((paths, staged))
    }

    /// Follows the drags out of compressed folders: each request waiting gets the copies once
    /// out, a failed copy says why in a box, a drag that ended without a drop stops its copy and
    /// lets go of it, and the copies of one a target took are handed over to it.
    pub(crate) fn poll_drag_copies(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let mut failed = Vec::new();
        for d in &mut self.drag_copies {
            for ev in d.job.poll() {
                match ev {
                    ArchiveEvent::Landed { .. } => d.landed = true,
                    ArchiveEvent::Failed { text, .. } => d.failed = Some(text),
                    ArchiveEvent::Left { .. }
                    | ArchiveEvent::Unread { .. }
                    | ArchiveEvent::Unflushed { .. }
                    | ArchiveEvent::Unsure { .. }
                    | ArchiveEvent::Unfinished { .. }
                    | ArchiveEvent::Locked { .. }
                    | ArchiveEvent::Taken(_)
                    | ArchiveEvent::Unkept { .. }
                    | ArchiveEvent::Changed { .. } => {}
                    ArchiveEvent::Finished => {
                        let out = d.landed && d.failed.is_none() && !d.job.meter().cancelled();
                        d.out = Some(out);
                        d.staged.done(out);
                        if out {
                            d.came_out = Some(Instant::now());
                            ctx.wake.wake_after(DRAG_HOLD);
                        }
                        failed.extend((d.failed.take()).map(|why| (d.archive.clone(), why)));
                    }
                }
            }
        }
        let mut left = Vec::new();
        self.drag_copies.retain_mut(|d| {
            let ended = (d.staged.ended(), d.out);
            if ended == (Some(true), Some(true)) {
                left.extend(d.links_left.take());
            }
            matches!(ended, (None, _) | (Some(true), None))
        });
        let failed: Vec<Reply> = (failed.into_iter())
            .map(|(archive, why)| self.copy_out_failed(&archive, why, ctx))
            .collect();
        let left =
            (left.into_iter()).map(|(title, text)| self.warning_over(None, &title, text, ctx));
        failed.into_iter().chain(left).reduce(Reply::and)
    }

    /// The dragged entries' image drawn at `scale`, and the point of it the pointer holds. An
    /// icon file or theme icon not yet decoded at `scale` is the listing's resampled until its
    /// decode lands (`wake` asks for the image again). Once another tab opened under the drag, the
    /// image drawn last stands, at the scale it was drawn at.
    pub(crate) fn drag_image(&mut self, ctx: &mut Ctx, scale: i32) -> Option<(Canvas, (i32, i32))> {
        let d = self.drag.as_ref()?;
        if self.tabs.current().map(|t| t.id) != d.tab || d.items.is_empty() {
            return d.image.clone();
        }
        let image = self.draw_drag_image(ctx, scale);
        if let Some(d) = self.drag.as_mut() {
            d.image = image.clone();
        }
        image
    }

    fn draw_drag_image(&mut self, ctx: &mut Ctx, scale: i32) -> Option<(Canvas, (i32, i32))> {
        let d = self.drag.as_ref()?;
        let s = scale.max(1);
        let lay = self.layout(ctx);
        let sl = self.view_layout(lay.view, ctx);
        let flat = matches!(self.sv.mode, Mode::List | Mode::Details);
        let px = match self.sv.mode {
            Mode::Tiles => 48,
            mode @ (Mode::Thumbnails | Mode::LargeThumbnails) => mode.thumb_px() as i32,
            Mode::Icons => iconview::grid_icon_px(sl.controls.text),
            Mode::List | Mode::Details => shellview::list_icon_px(sl.controls.text),
        };
        let (mode, worn_s) = (self.sv.mode, ctx.icons.scale());
        let icon_of = |e: &shellview::Entry| match mode {
            Mode::Tiles => e.icon48.clone(),
            Mode::Thumbnails | Mode::LargeThumbnails => e.thumb_icon.clone(),
            Mode::Icons => e.icon32.clone(),
            Mode::List | Mode::Details => shellview::list_icon(e, px, worn_s).cloned(),
        };
        // A List or Details image holds only the rows on screen, so a large selection fetches no icons it won't draw.
        let shown: Vec<(usize, (i32, i32))> = d
            .items
            .iter()
            .filter_map(|&i| sl.cells.get(i).map(|c| (i, *c)))
            .filter(|(_, c)| !flat || !c.intersect(&sl.body).is_empty())
            .map(|(i, c)| (i, (c.x, c.y)))
            .collect();
        let theme = ctx.theme.scaled(s);
        let cell = iconview::Cell::folder(ctx.theme.text);
        // A large selection makes no icons that the image's cut leaves out.
        let cut = match self.sv.mode {
            Mode::List | Mode::Details => None,
            Mode::Icons => {
                let cells: Vec<Rect> =
                    shown.iter().map(|&(_, (x, y))| Rect::new(x, y, cell.w, cell.h)).collect();
                Some(iconview::drag_cut(theme.text, &cells, d.origin)?.0)
            }
            _ => {
                let cells: Vec<Rect> = shown.iter().map(|&(i, _)| sl.cells[i]).collect();
                Some(shellview::grid_drag_cut(theme.text, &cells, d.origin)?.0)
            }
        };
        let cut: Option<HashSet<usize>> = cut.map(|held| held.into_iter().collect());
        let drawn = ctx.icons.scale();
        ctx.icons.set_scale(s);
        let icons: Vec<Option<Canvas>> = shown
            .iter()
            .enumerate()
            .map(|(at, &(i, _))| {
                if cut.as_ref().is_some_and(|held| !held.contains(&at)) {
                    return None;
                }
                let e = self.sv.entries.get(i)?;
                let thumb = e.thumb.as_ref().filter(|_| self.sv.mode.frames());
                let mut icon = match thumb {
                    Some(t) => device_px(Canvas::clone(t), s),
                    None => {
                        let worn = icon_of(e)?;
                        let icon = match worn.scale() == s {
                            true => None,
                            false => self.list_icons.fetch_held(&worn, px, &ctx.icons),
                        };
                        device_px(icon.unwrap_or_else(|| (*worn).clone()), s)
                    }
                };
                if e.cut {
                    icon.fade(1, 2);
                }
                Some(icon)
            })
            .collect();
        ctx.icons.set_scale(drawn);
        (self.list_icons).decode_misses(s, ctx.icons.theme(), &ctx.wake);
        if self.sv.mode != Mode::Icons {
            let rows: Vec<shellview::DragRow> = shown
                .iter()
                .zip(&icons)
                .map(|(&(index, _), icon)| shellview::DragRow { index, icon: icon.as_ref() })
                .collect();
            let (image, grab) =
                shellview::drag_image(&theme, &ctx.text, &self.sv, &sl, &rows, d.origin)?;
            return Some((image.at_scale(s), grab));
        }
        let ghosts: Vec<Ghost> = shown
            .iter()
            .zip(&icons)
            .filter_map(|(&(i, at), icon)| {
                let e = self.sv.entries.get(i)?;
                Some(Ghost { at, name: &e.name, icon: icon.as_ref(), shortcut: e.link })
            })
            .collect();
        let ground = iconview::Ground::Window;
        let (image, grab) =
            iconview::drag_image(&theme, &ctx.text, &ghosts, cell, d.origin, ground)?;
        Some((image.at_scale(s), grab))
    }

    pub(crate) fn drag_release(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
        let Some(d) = self.drag.take() else {
            return Reply::none();
        };
        // A started drag is the compositor's, so this release is one it
        // refused to start; nothing is left to do.
        if d.started {
            return Reply::none();
        }
        let pressed = self.index_of(&d.pressed);
        if d.button != BTN_LEFT {
            self.sync_undo();
            return match pressed {
                Some(i) => self.entry_menu_at(i, (x, y), ctx, false),
                None => Reply::redraw(),
            };
        }
        if let (Some(i), Some(click)) = (pressed, d.pending_click) {
            self.sv.selection.click(i, click);
            self.refresh_chrome(ctx);
        }
        Reply::redraw()
    }

    pub(crate) fn drag_ended(&mut self) -> Reply {
        self.drag = None;
        Reply::none()
    }

    pub(crate) fn item_menu_at(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
        self.sync_undo();
        let lay = self.layout(ctx);
        let sl = self.view_layout(lay.view, ctx);
        match shellview::hit(&self.sv, &sl, x, y, &ctx.text, ctx.theme.fonts.size_px) {
            shellview::Hit::Entry(i) => self.entry_menu_at(i, (x, y), ctx, false),
            shellview::Hit::Background => {
                // The menu is the folder's: none of its rows may find a selection to act on. The
                // keyboard stays on its entry.
                if !self.sv.selection.is_empty() {
                    self.sv.selection.set.clear();
                    self.sv.selection.anchor = None;
                    self.refresh_chrome(ctx);
                }
                let menu = crate::menus::background_menu(&self.menu_state());
                self.popup = Some(Popup::new((x, y), menu, ctx, false));
                Reply::redraw()
            }
            // A scroll bar keeps the selection, and the folder's menu would act on it.
            _ => Reply::redraw(),
        }
    }

    pub(crate) fn entry_menu_at(
        &mut self,
        i: usize,
        at: (i32, i32),
        ctx: &mut Ctx,
        by_keyboard: bool,
    ) -> Reply {
        if let Some(place) = self.shell_row(i) {
            self.sv.selection.set_only(Some(i));
            self.menu_paste = None;
            let menu = crate::menus::shell_row_menu(&place);
            self.popup = Some(Popup::new(at, menu, ctx, by_keyboard));
            return Reply::redraw();
        }
        if !self.sv.selection.set.contains(&i) {
            self.sv.selection.set_only(Some(i));
        }
        let mut waits = repriseapp::iconjobs::IconWaits::default();
        let state = self.item_menu_state(i, &mut waits, ctx);
        let item = state.item.as_ref().expect("an item's state");
        let menu = crate::menus::item_menu(&state, item.kind, &item.open_with, &item.send_to);
        self.popup = Some(Popup::new(at, menu, ctx, by_keyboard).waiting(waits));
        Reply::redraw()
    }

    /// The menu state for entry `i`'s own rows: the item's facts, its kind, and its Open With and
    /// Send To rows read now, whose icons `waits` waits on. Paste on the item pastes where it says.
    pub(crate) fn item_menu_state(
        &mut self,
        i: usize,
        waits: &mut repriseapp::iconjobs::IconWaits,
        ctx: &mut Ctx,
    ) -> crate::menus::MenuState {
        use crate::fileops::PasteTo;
        use crate::menus::ItemKind;
        use reprisefs::itemmenu::{Facts, Kind};
        use reprisefs::program::Program;
        if self.items.get(i).is_some_and(|it| it.mime.as_deref() == Some("application/zip")) {
            self.defaults(ctx);
        }
        let item = self.items.get(i);
        self.menu_paste = item.and_then(|it| match it.shortcut.as_deref() {
            _ if it.is_dir => Some(PasteTo::Folder(it.path.clone(), None)),
            _ if self.takes_into_zip(it) => Some(PasteTo::Zip(it.path.clone())),
            Some(reprisefs::apps::Shortcut::App(app)) => {
                Some(PasteTo::App { app: Box::new(app.clone()), launcher: it.path.clone() })
            }
            _ => None,
        });
        let kind = match (&self.menu_paste, item.and_then(|it| it.program)) {
            (Some(PasteTo::Folder(..)), _) => ItemKind::Folder,
            (Some(PasteTo::App { app, .. }), _) => {
                ItemKind::Launcher { takes_files: app.opens_files() }
            }
            (_, Some(Program::Script)) => ItemKind::Script(repriseconf::current().script_open),
            _ => ItemKind::File,
        };
        let zip_password = match &self.menu_paste {
            Some(PasteTo::Zip(zip)) if self.sv.selection.set.len() == 1 => {
                let zip = zip.clone();
                let flags = move || reprisefs::archive::zip_flags_encryption(&zip);
                // Late, it reads as none: what the row starts reads the zip again.
                Some(self.read_job(ctx, flags).unwrap_or(false))
            }
            _ => None,
        };
        let open_with =
            if kind.is_file() { self.build_open_with(i, waits, ctx) } else { Vec::new() };
        let folder = self.picked().any(|(_, it)| it.is_folder());
        let send_to = self.build_send_to(folder, waits, ctx);
        let pinned =
            (self.selected_target()).map(|t| reprisefs::pins::is_pinned(&self.pinned(), t));
        // Play leaves an album's cover out, and so does its menu. It leaves folders out too, which
        // a menu that says Play must not.
        let plays = self.picked_plays().is_some() && !self.picked().any(|(_, it)| it.is_dir);
        let play = plays || self.picked_song_folder().is_some();
        crate::menus::MenuState {
            facts: Facts {
                extract: self.extract_label(),
                compress: self.compress_label(),
                no_bsdtar: !reprisefs::archive::has_bsdtar(),
                cannot_extract: !self.can_extract(),
                disk_image: self.selected_disk_image().is_some(),
                play,
                enqueue: play && self.enqueuer(ctx).is_some(),
                print: !plays && self.offers_print(i),
                edit: !plays && self.offers_edit(i),
                rotate: !plays && self.offers_rotate(),
                sort_photos: !plays && self.offers_sort_photos(),
                background: !plays && self.offers_background(i),
                allow_launching: self.offers_allow_launching(i),
                start_menu: self.lone_startable().map(|p| reprisefs::startentry::present(&p)),
                zip_password,
                pinned,
                ..Facts::new(Kind::File)
            },
            paste_into_zip: matches!(self.menu_paste, Some(PasteTo::Zip(_))),
            item: Some(crate::menus::ItemRows { kind, open_with, send_to }),
            ..self.menu_state()
        }
    }

    pub(crate) fn cancel_item_drag(&mut self) -> bool {
        if self.drag.as_ref().is_some_and(|d| !d.started) {
            self.drag = None;
            return true;
        }
        false
    }

    pub(crate) fn drag_enter(
        &mut self,
        x: i32,
        y: i32,
        offered: Offered,
        own: bool,
        ctx: &Ctx,
    ) -> Reply {
        // For a zip under the pointer ([`Explorer::takes_into_zip`]).
        if self.items.iter().any(|it| it.mime.as_deref() == Some("application/zip")) {
            self.defaults(ctx);
        }
        let paths =
            self.drag.as_ref().filter(|d| own && d.started).map(|d| d.paths.as_slice().into());
        self.drop_facts.clear();
        self.incoming = Some(Incoming { offered, own, paths, at: (x, y) });
        self.drag_answer(x, y, ctx)
    }

    pub(crate) fn drag_files(&mut self, paths: Vec<PathBuf>, ctx: &Ctx) -> Reply {
        let Some(inc) = self.incoming.as_mut() else {
            return Reply::none();
        };
        if inc.paths.is_none() {
            inc.paths = Some(paths.into());
        }
        let (x, y) = inc.at;
        self.drag_answer(x, y, ctx)
    }

    pub(crate) fn drag_over(&mut self, x: i32, y: i32, ctx: &Ctx) -> Reply {
        let Some(inc) = self.incoming.as_mut() else {
            return Reply::none();
        };
        inc.at = (x, y);
        self.drag_answer(x, y, ctx)
    }

    pub(crate) fn drag_leave(&mut self) -> Reply {
        self.incoming = None;
        self.address.combo.drag_leave();
        self.sv.drop_target = None;
        self.tree.drop_hilight = None;
        self.light_crumb(None);
        self.resting = None;
        self.drop_edge = None;
        if self.tab_press.is_none() {
            self.tabs.strip.hover(None);
        }
        Reply::redraw()
    }

    /// The drag left, or drop `landed` brought no data and is forgotten; its drag already ended
    /// when it landed, so the drag over the window now stays. A box says so, unless one is up or
    /// the drag tells of its own failure ([`Landed::own`]).
    pub(crate) fn drag_gone(&mut self, landed: Option<DropId>, ctx: &mut Ctx) -> Reply {
        let Some(drop) = landed else {
            return self.drag_leave();
        };
        match self.landed.remove(&drop) {
            Some(l) if !l.own && self.dialogs.is_empty() => self.drop_brought_nothing(ctx),
            _ => Reply::none(),
        }
    }

    fn drop_brought_nothing(&mut self, ctx: &mut Ctx) -> Reply {
        let text = tr!("drag-brought-nothing");
        self.message_box(&tr!("drag-brought-nothing-title"), text, ctx)
    }

    /// The drag was dropped at (`x`, `y`) as `drop`, and ends: what it lands on is picked now,
    /// since the view and the next drag can change it before the data arrives.
    pub(crate) fn drag_landed(&mut self, x: i32, y: i32, drop: DropId, ctx: &Ctx) -> Reply {
        let on = self.landing(x, y, ctx);
        let (link, own) = self
            .incoming
            .as_ref()
            .map_or((false, false), |i| (i.offered.link, i.own || i.out_of_a_zip()));
        if let Some(on) = on {
            self.landed.insert(drop, Landed { on, link, own });
        }
        self.drag_leave()
    }

    /// What a drop at (`x`, `y`) lands on: the address field where it shows the drop caret,
    /// else the folder under it.
    fn landing(&self, x: i32, y: i32, ctx: &Ctx) -> Option<LandedOn> {
        if let (Some(caret), Some(al)) = (self.address.combo.drop_x, self.address_layout(ctx)) {
            let px = ctx.theme.fonts.size_px;
            let at = self.address.combo.edit_index(&ctx.text, px, caret - al.combo.text.x);
            return Some(LandedOn::Address(at));
        }
        let paths = self.incoming.as_ref().and_then(|i| i.paths.clone());
        let over = self.drag_target(x, y, paths.as_deref().unwrap_or(&[]), ctx)?;
        if let Target::TreeBin(_) = over {
            return Some(LandedOn::Bin);
        }
        if let Target::Launcher(i) = over {
            let app = self.file_launcher(i)?;
            let path = self.items.get(i)?.path.clone();
            return Some(LandedOn::App { path, app: Box::new(app.clone()) });
        }
        let dir = self.target_dir(&over)?;
        let target = self.at_click(&dir, ctx);
        Some(LandedOn::Folder(dir, target))
    }

    /// Lights the segment of crumb `i` as the drop's target, or none; true when that changed.
    fn light_crumb(&mut self, i: Option<usize>) -> bool {
        if self.crumb_drop == i {
            return false;
        }
        self.crumb_drop = i;
        self.navrow.crumbs.hot = i.map(breadcrumb::Hit::Segment);
        true
    }

    /// The drag is at (`x`, `y`): a closed tab there lights, and what opens there starts its wait
    /// ([`Explorer::rest_tick`]). Whether the lit tab changed, and whether one waits.
    fn rest_on(&mut self, x: i32, y: i32, ctx: &Ctx) -> (bool, bool) {
        let closed = self.tab_at(x, y, ctx).filter(|&i| i != self.tabs.strip.open);
        let tab = closed.and_then(|i| self.tabs.list.get(i)).map(|t| Rest::Tab(t.id));
        let rest = tab.or_else(|| {
            let row = self.tree_row_at(x, y, ctx)?;
            let path = self.tree.visible().get(row)?.path.clone();
            let opens = self.tree.node(&path).is_some_and(|n| n.has_children && !n.expanded);
            self.node_at(&path).filter(|_| opens).map(Rest::Node)
        });
        if self.resting.as_ref().map(|(r, _)| r) != rest.as_ref() {
            self.resting = rest.map(|r| (r, Instant::now()));
        }
        (self.tabs.strip.hover(closed), self.resting.is_some())
    }

    /// A tick at `now` while a drag rests: past [`TAB_OPENS_AFTER`] the tab opens or the node
    /// expands, and the drag is answered for what it shows.
    pub(crate) fn rest_tick(&mut self, now: Instant, ctx: &mut Ctx) -> Reply {
        let Some((rest, since)) = self.resting.clone() else {
            return Reply::none();
        };
        let Some((x, y)) = self.incoming.as_ref().map(|i| i.at) else {
            self.resting = None;
            return Reply::none();
        };
        if now.saturating_duration_since(since) < TAB_OPENS_AFTER {
            return Reply { tick: true, ..Reply::none() };
        }
        self.resting = None;
        let opened = match rest {
            Rest::Tab(id) => {
                let Some(tab) = self.tabs.list.iter().position(|t| t.id == id) else {
                    return Reply::none();
                };
                self.switch_tab(tab, ctx)
            }
            Rest::Node(node) => {
                let row = (self.node_path(&node))
                    .filter(|p| self.tree.node(p).is_some_and(|n| !n.expanded))
                    .and_then(|p| self.tree.visible().iter().position(|r| r.path == p));
                let (Some(i), Some(tl)) = (row, self.tree_layout(ctx)) else {
                    return Reply::none();
                };
                if let Some(p) = self.tree.toggle(i, &tl).fill {
                    self.fill_node(p, ctx);
                }
                Reply::redraw()
            }
        };
        opened.and(self.drag_answer(x, y, ctx))
    }

    /// Starts the wait for a scroll near an end of the view or the tree; true while one runs.
    fn near_edge(&mut self, x: i32, y: i32, ctx: &Ctx) -> bool {
        let lay = self.layout(ctx);
        let edge = if lay.view.contains(x, y) {
            let sl = self.view_layout(lay.view, ctx);
            shellview::drop_edge(&self.sv, &sl, (x, y)).map(DropEdge::View)
        } else if lay.bar.is_some_and(|bl| bl.body.contains(x, y)) {
            let dir = (self.tree_layout(ctx))
                .and_then(|tl| self.tree.drop_edge(&tl, (x, y), ctx.theme.text));
            dir.map(DropEdge::Tree)
        } else {
            None
        };
        if self.drop_edge.map(|(e, _)| e) != edge {
            self.drop_edge = edge.map(|e| (e, Instant::now() + SCROLLS_AFTER));
        }
        edge.is_some()
    }

    /// A tick at `now` while a drag rests near an end: a row further once that is due, and the drag
    /// answered for what is under it then. The wait ends where nothing is left to scroll.
    pub(crate) fn edge_tick(&mut self, now: Instant, ctx: &mut Ctx) -> Reply {
        let Some(((edge, due), (x, y))) = self.drop_edge.zip(self.incoming.as_ref().map(|i| i.at))
        else {
            return Reply::none();
        };
        if now < due {
            return Reply { tick: true, ..Reply::none() };
        }
        let scrolled = match edge {
            DropEdge::View(dir) => {
                let sl = self.view_layout(self.layout(ctx).view, ctx);
                shellview::scroll(&mut self.sv, dir, &sl)
            }
            DropEdge::Tree(dir) => {
                let tl = self.tree_layout(ctx);
                tl.is_some_and(|tl| self.tree.scroll(i64::from(dir), &tl))
            }
        };
        if !scrolled {
            self.drop_edge = None;
            return Reply::none();
        }
        self.drop_edge = Some((edge, now + SCROLLS_EVERY));
        self.request_thumbs(ctx);
        Reply::redraw().and(self.drag_answer(x, y, ctx))
    }

    /// The Folders row under (`x`, `y`), its expander included.
    fn tree_row_at(&self, x: i32, y: i32, ctx: &Ctx) -> Option<usize> {
        let lay = self.layout(ctx);
        if !lay.bar.is_some_and(|bl| bl.body.contains(x, y)) {
            return None;
        }
        match self.tree.hit(&self.tree_layout(ctx)?, x, y) {
            treeview::Hit::Row(i) | treeview::Hit::Expander(i) => Some(i),
            _ => None,
        }
    }

    fn drag_answer(&mut self, x: i32, y: i32, ctx: &Ctx) -> Reply {
        let Some(offered) = self.incoming.as_ref().map(|i| i.offered) else {
            return Reply::none();
        };
        let (tab_lit, waits) = self.rest_on(x, y, ctx);
        let waits = self.near_edge(x, y, ctx) || waits;
        // A crumb takes the drop as a folder, so the field's caret from a pass over it goes.
        let on_crumb = self.crumb_at(x, y, ctx).is_some();
        if on_crumb {
            self.address.combo.drag_leave();
        }
        if let Some(kind) = fielddrop::kind_for(offered)
            && !on_crumb
            && self.address_drag(x, y, ctx)
        {
            self.sv.drop_target = None;
            self.tree.drop_hilight = None;
            self.light_crumb(None);
            return Reply {
                redraw: true,
                tick: self.address_scroll(ctx).is_some() || waits,
                ..Reply::drag_accept(Some(fielddrop::accept_as(kind, Actions::default())))
            };
        }
        let paths = self.incoming.as_ref().and_then(|i| i.paths.clone());
        let over = drop_kind(offered)
            .and_then(|_| self.drag_target(x, y, paths.as_deref().unwrap_or(&[]), ctx));
        // The drag's list was read and holds web addresses only.
        let no_files = paths.as_deref().is_some_and(<[_]>::is_empty);
        let accept = match over {
            Some(Target::TreeBin(_))
                if paths.as_deref().is_some_and(crate::fileops::all_bin_entries) =>
            {
                None
            }
            Some(Target::TreeBin(_)) => bin_accept(offered),
            Some(Target::Launcher(_)) if no_files => None,
            Some(Target::Launcher(_)) => launcher_accept(offered),
            _ => self.folder_accept(over, offered, paths.as_deref(), ctx),
        };
        let (entry, row, crumb) = match over.filter(|_| accept.is_some()) {
            Some(Target::ViewEntry(i) | Target::Launcher(i)) => (Some(i), None, None),
            Some(Target::TreeRow(i) | Target::TreeBin(i)) => (None, Some(i), None),
            Some(Target::Crumb(i)) => (None, None, Some(i)),
            _ => (None, None, None),
        };
        let redraw = self.sv.drop_target != entry || self.tree.drop_hilight != row;
        let redraw = self.light_crumb(crumb) || redraw || tab_lit;
        self.sv.drop_target = entry;
        self.tree.drop_hilight = row;
        Reply { redraw, tick: waits, ..Reply::drag_accept(accept) }
    }

    /// What a drop on folder target `over` is answered with, None where it lands in no folder.
    fn folder_accept(
        &mut self,
        over: Option<Target>,
        offered: Offered,
        paths: Option<&[PathBuf]>,
        ctx: &Ctx,
    ) -> Option<Accept> {
        let files = paths.unwrap_or(&[]);
        let dir = self.target_dir(&over?)?;
        if self.zip_into(&dir).is_some() {
            // A zip takes copies only.
            return Some(accept_for(offered, Some(&[]), Facts::default()));
        }
        let facts = self.facts(files, &dir, ctx).unwrap_or_default();
        Some(accept_for(offered, paths, facts))
    }

    /// The data of `drop`: it goes where it landed ([`Explorer::drag_landed`]), and a drop that
    /// landed on nothing is refused.
    pub(crate) fn drag_drop(
        &mut self,
        (x, y): (i32, i32),
        data: Dropped,
        action: DragAction,
        source: Actions,
        drop: DropId,
        ctx: &mut Ctx,
    ) -> Reply {
        let asks = action == DragAction::Ask;
        let Some(Landed { on, link, own }) = self.landed.remove(&drop) else {
            return nothing(asks);
        };
        let (action, source) = match link {
            true => (
                match action {
                    DragAction::Move => DragAction::Copy,
                    a => a,
                },
                Actions { move_: false, ..source },
            ),
            false => (action, source),
        };
        let (dir, target) = match on {
            LandedOn::Address(at) => return self.address_drop(&data, at, action, ctx),
            LandedOn::Bin => return self.bin_drop(data, asks, ctx),
            LandedOn::App { path, app } => return self.app_drop(data, &path, &app, asks, ctx),
            LandedOn::Folder(dir, target) => (dir, target),
        };
        let (paths, links) = split_drop(data);
        if paths.is_empty() && links.is_empty() && !own {
            return self.drop_brought_nothing(ctx).and(nothing(asks));
        }
        // The files may be known only now, so the folder picked at the landing is checked again.
        if !self.takes_drop(&paths, &dir) {
            return nothing(asks);
        }
        let links = if source.copy { links } else { Vec::new() };
        if paths.is_empty() {
            if links.is_empty() {
                return nothing(asks);
            }
            let reply = self.drop_links(links, (&dir, target), ctx);
            return answered(reply, asks, DragAction::Copy);
        }
        let op = match action {
            DragAction::Move => DropOp::Move,
            DragAction::Copy => DropOp::Copy,
            DragAction::Ask => {
                // Our own drag asks with the left button only for a
                // shortcut; the compositor asks for the right one too.
                let shortcut = own && self.drag.as_ref().is_some_and(|d| d.button == BTN_LEFT);
                let on_device = self.facts(&paths, &dir, ctx).unwrap_or_default().on_device;
                let default = ask_default(shortcut, source.move_ && on_device);
                let menu = crate::menus::drop_menu(default, source);
                self.pending_drop = Some(PendingDrop { paths, links, dir, target, source });
                self.popup = Some(Popup::new((x, y), menu, ctx, false));
                self.drop_asked = Some(std::time::Instant::now());
                self.drop_left = false;
                // A drop from another program left the keyboard there: the window comes
                // forward so the menu's grab takes it.
                return Reply { raise: Some(crate::MAIN), ..Reply::redraw() };
            }
        };
        self.land(paths, links, (&dir, target), op, ctx)
    }

    /// Files dropped on the Recycle Bin go there through Delete's Confirm box; its own items stay.
    fn bin_drop(&mut self, data: Dropped, asks: bool, ctx: &mut Ctx) -> Reply {
        let (paths, _) = split_drop(data);
        if paths.is_empty() || crate::fileops::all_bin_entries(&paths) {
            return nothing(asks);
        }
        let reply = self.confirm_delete_paths(paths, false, ctx);
        answered(reply, asks, DragAction::Move)
    }

    /// Files dropped on launcher `launcher` open in its program; web links and the launcher itself
    /// are left.
    fn app_drop(
        &mut self,
        data: Dropped,
        launcher: &Path,
        app: &reprisefs::apps::AppEntry,
        asks: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let (mut paths, _) = split_drop(data);
        paths.retain(|p| !reprisefs::ops::same_file(p, launcher));
        if paths.is_empty() {
            return nothing(asks);
        }
        let reply = self.open_in_app(app, &paths, ctx);
        answered(reply, asks, DragAction::Copy)
    }

    fn land(
        &mut self,
        paths: Vec<PathBuf>,
        links: Vec<Uri>,
        (dir, target): (&Path, AtClick),
        op: DropOp,
        ctx: &mut Ctx,
    ) -> Reply {
        let mut reply = Reply::redraw();
        if !links.is_empty() {
            reply = self.drop_links(links, (dir, target.clone()), ctx);
        }
        if op == DropOp::Move && self.in_place(&paths, dir, ctx) {
            return reply;
        }
        self.dropped_at = Some(std::time::Instant::now());
        // The drop menu's pick was a press, which ends the drag's hold on the selection.
        if op == DropOp::Move {
            self.dragged = paths.clone();
        }
        let put = self.drop_into(&paths, (dir, Some(target)), op, ctx);
        Reply { redraw: reply.redraw || put.redraw, ..put }
    }

    pub(crate) fn drop_pending(&mut self, op: DropOp, ctx: &mut Ctx) -> Reply {
        let Some(p) = self.pending_drop.take() else {
            return Reply::none();
        };
        let in_place = op == DropOp::Move && self.in_place(&p.paths, &p.dir, ctx);
        let answer =
            if in_place { answer_for(DropOp::Copy, p.source) } else { answer_for(op, p.source) };
        let Some(answer) = answer else {
            return Reply::answer_drop(None);
        };
        Reply {
            answer_drop: Some(Some(answer)),
            ..self.land(p.paths, p.links, (&p.dir, p.target), op, ctx)
        }
    }

    pub(crate) fn cancel_pending_drop(&mut self) -> Reply {
        match self.pending_drop.take() {
            Some(_) => Reply::answer_drop(None),
            None => Reply::none(),
        }
    }

    pub(crate) fn drop_cancelled(&mut self) -> Reply {
        self.pending_drop = None;
        if self.drop_menu_up() {
            self.popup = None;
        }
        Reply::redraw()
    }

    /// The keyboard went elsewhere, or the pointer left a window that never got it: a drop menu
    /// up closes, and [`Explorer::settle_drop`] cancels its drop.
    pub(crate) fn close_drop_menu(&mut self) -> bool {
        if self.drop_menu_up() {
            self.popup = None;
            return true;
        }
        false
    }

    /// The pointer left the window or its menu. A drop menu without the keyboard closes, which
    /// cancels its drop, once [`DROP_MENU_GRACE`] has passed since it asked for the keyboard and
    /// the pointer stayed off: moving onto the menu leaves the window first. Whether to tick.
    pub(crate) fn drop_menu_left(&mut self) -> bool {
        self.drop_left = !self.keyboard && self.drop_menu_up();
        self.drop_left
    }

    /// The pointer is back on the window or its menu.
    pub(crate) fn drop_menu_back(&mut self) {
        self.drop_left = false;
    }

    /// A tick at `now` while the pointer is off a drop menu without the keyboard: whether the menu
    /// closed, and whether to tick again.
    pub(crate) fn drop_left_tick(&mut self, now: std::time::Instant) -> (bool, bool) {
        if !self.drop_left {
            return (false, false);
        }
        if self.keyboard || !self.drop_menu_up() {
            self.drop_left = false;
            return (false, false);
        }
        let asked = self.drop_asked.unwrap_or(now);
        if now.saturating_duration_since(asked) < DROP_MENU_GRACE {
            return (false, true);
        }
        self.drop_left = false;
        (self.close_drop_menu(), false)
    }

    fn drop_menu_up(&self) -> bool {
        self.popup.as_ref().is_some_and(|p| matches!(p.command(&[0]), Command::Drop(_)))
    }

    pub(crate) fn settle_drop(&mut self, reply: Reply) -> Reply {
        if self.pending_drop.is_none() || self.drop_menu_up() {
            return reply;
        }
        self.pending_drop = None;
        Reply { answer_drop: Some(None), ..reply }
    }

    /// `paths` put into `dir` by `op`; Recycle Bin items move out only, as a Restore there.
    pub(crate) fn drop_into(
        &mut self,
        paths: &[PathBuf],
        (dir, target): (&Path, Option<AtClick>),
        op: DropOp,
        ctx: &mut Ctx,
    ) -> Reply {
        if !paths.is_empty() && crate::fileops::all_bin_entries(paths) {
            return match op {
                DropOp::Move => {
                    self.paste_from_bin(paths.to_vec(), (dir.to_path_buf(), target), None, ctx)
                }
                DropOp::Copy | DropOp::Shortcut => Reply::none(),
            };
        }
        let since = (self.place.path().as_deref() == Some(dir)).then_some(self.touches);
        self.put_batch(paths, (dir, target), op, since, None, ctx)
    }

    fn drop_links(
        &mut self,
        links: Vec<Uri>,
        (dir, target): (&Path, AtClick),
        ctx: &mut Ctx,
    ) -> Reply {
        if let Some(into) = self.zip_into(dir) {
            return self.put_links_in_zip(links, into, ctx);
        }
        let dir = dir.to_path_buf();
        let at = dir.clone();
        let title = reprisefs::dropdata::made_by(&links).failure_title();
        let since = Some(self.touches);
        let work = move |gate: &Gate| {
            if !gate.change(&at) {
                return ((Vec::new(), Ok(())), Vec::new());
            }
            let (files, result) = write_links(&links, &target);
            let made = files.iter().map(|(path, _)| path.clone()).collect();
            let news = files.into_iter().map(|(path, id)| Undoable::New(path, id)).collect();
            ((made, result), vec![news])
        };
        let acted = self.act_undoably(
            ctx,
            crate::acting::Action::changes(&title),
            work,
            move |ex, (made, result), ctx| {
                let reply = if ex.place.path().as_deref() == Some(&*dir) {
                    let reply = ex.refresh(ctx);
                    ex.select_once_listed(ex.place.clone(), made, since, ctx);
                    reply
                } else {
                    Reply::redraw()
                };
                match result {
                    Ok(()) => reply,
                    Err(text) => ex.message_box(&title, text, ctx),
                }
            },
        );
        Reply::redraw().and(acted)
    }

    /// The Address field's layout: its band's, or under the shell layout the field alone over
    /// the nav row's address.
    pub(crate) fn address_layout(&self, ctx: &Ctx) -> Option<addressbar::Layout> {
        let cm = ctx.theme.controls();
        if let Some(sl) = self.shell_layout(ctx) {
            return Some(addressbar::field_layout(&self.address, sl.row.address, &cm));
        }
        let r = self.layout(ctx).address?;
        let px = ctx.theme.fonts.size_px;
        Some(addressbar::layout(&self.address, &ctx.text, px, r, &cm))
    }

    /// A drag at (`x`, `y`) over the address field shows its drop caret there: `true` when the
    /// field takes it.
    fn address_drag(&mut self, x: i32, y: i32, ctx: &Ctx) -> bool {
        match self.address_layout(ctx) {
            Some(al) => self.address.combo.drag_over(&al.combo, x, y),
            None => {
                self.address.combo.drag_leave();
                false
            }
        }
    }

    fn address_scroll(&self, ctx: &Ctx) -> Option<usize> {
        let al = self.address_layout(ctx)?;
        let px = ctx.theme.fonts.size_px;
        self.address.combo.drag_scroll(&al.combo, &ctx.text, px)
    }

    /// The tick while a drag rests on the address field: a step at its edge.
    pub(crate) fn address_tick(&mut self, ctx: &Ctx) -> Reply {
        let (Some(_), Some(al)) = (self.address.combo.drop_x, self.address_layout(ctx)) else {
            return Reply::none();
        };
        let px = ctx.theme.fonts.size_px;
        if !self.address.combo.drag_tick(&al.combo, &ctx.text, px) {
            return Reply::none();
        }
        Reply { tick: self.address_scroll(ctx).is_some(), ..Reply::redraw() }
    }

    /// A drop on the address field: its text, or the files' paths, go in at byte `at`, where the
    /// drop caret was when it landed, and the field takes the keyboard.
    fn address_drop(&mut self, data: &Dropped, at: usize, action: DragAction, ctx: &Ctx) -> Reply {
        let shows = self.address_layout(ctx).is_some();
        let line = fielddrop::line(data);
        let edit = self.address.combo.edit.as_mut().filter(|_| shows);
        let took = edit.is_some_and(|e| e.drop_text(at, &line));
        if took {
            self.focus = crate::Focus::Address;
        }
        Reply {
            answer_drop: (action == DragAction::Ask).then_some(took.then_some(DragAction::Copy)),
            ..Reply::redraw()
        }
    }

    /// Whether a move of `paths` into `dir` leaves them where they are; by their names while the
    /// [`Facts`] are unknown.
    fn in_place(&mut self, paths: &[PathBuf], dir: &Path, ctx: &Ctx) -> bool {
        self.facts(paths, dir, ctx).map_or_else(|| named_in_place(paths, dir), |f| f.in_place)
    }

    /// [`Facts`] of `paths` against `dir`, read once per folder a drag rests on: the first ask waits
    /// the listing wait, later ones take a late answer once it has come. At most [`FACTS_OUT`]
    /// reads are out at once; past that a new folder answers `None`.
    fn facts(&mut self, paths: &[PathBuf], dir: &Path, ctx: &Ctx) -> Option<Facts> {
        if paths.is_empty() {
            return Some(Facts::default());
        }
        for f in &mut self.drop_facts {
            if let Err(job) = &f.read
                && let Some(read) = job.take()
            {
                f.read = Ok(read);
            }
        }
        if let Some(f) = self.drop_facts.iter().find(|f| f.dir == dir && f.paths == paths) {
            return f.read.as_ref().ok().copied();
        }
        if self.drop_facts.iter().filter(|f| f.read.is_err()).count() >= FACTS_OUT {
            return None;
        }
        let (p, d) = (paths.to_vec(), dir.to_path_buf());
        let read = self.read_job(ctx, move || Facts {
            on_device: all_on_device(&p, &d),
            in_place: lands_in_place(&p, &d),
        });
        let facts = read.as_ref().ok().copied();
        self.drop_facts.push(FactsRead { paths: paths.to_vec(), dir: dir.to_path_buf(), read });
        facts
    }

    pub(crate) fn drag_target(
        &self,
        x: i32,
        y: i32,
        paths: &[PathBuf],
        ctx: &Ctx,
    ) -> Option<Target> {
        if let Some(i) = self.crumb_at(x, y, ctx) {
            let dir = self.crumb_dir(i)?;
            return self.takes_drop(paths, &dir).then_some(Target::Crumb(i));
        }
        if let Some(i) = self.tab_at(x, y, ctx) {
            let dir = self.tab_dir(i)?;
            return self.takes_drop(paths, &dir).then_some(Target::Tab(i));
        }
        let lay = self.layout(ctx);
        let px = ctx.theme.fonts.size_px;
        if lay.view.contains(x, y) {
            // A read-only place's entries take no drop: a drive under Computer is a directory with
            // a mount path, and a drop there would write into the mount. The tree branch checks the
            // same through `writable_dir`.
            let here = self.drop_dir()?;
            let sl = self.view_layout(lay.view, ctx);
            let shellview::Hit::Entry(i) = shellview::cell_hit(&self.sv, &sl, x, y) else {
                return self.takes_drop(paths, &here).then_some(Target::Background);
            };
            if self.file_launcher(i).is_some() {
                let only_own = self.items.get(i).is_some_and(|it| {
                    let own = |p: &PathBuf| reprisefs::ops::same_file(p, &it.path);
                    !paths.is_empty() && paths.iter().all(own)
                });
                return (!only_own).then_some(Target::Launcher(i));
            }
            if self.fileless_launcher(i) {
                return None;
            }
            return match self.entry_dir(i) {
                Some(dir) => self.takes_drop(paths, &dir).then_some(Target::ViewEntry(i)),
                None if self.plain_file(i) => {
                    self.takes_drop(paths, &here).then_some(Target::Background)
                }
                None => None,
            };
        }
        let (Some(bl), Some(frame)) = (&lay.bar, lay.tree) else {
            return None;
        };
        if !bl.body.contains(x, y) {
            return None;
        }
        let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &ctx.theme.controls());
        let treeview::Hit::Row(i) = self.tree.hit(&tl, x, y) else {
            return None;
        };
        let place = self.tree.visible().get(i).and_then(|r| self.place_of(&r.path))?;
        if place == Place::RecycleBin {
            return Some(Target::TreeBin(i));
        }
        let dir = self.tree_drop_dir(&place)?;
        // A folder cannot be dropped into itself or into its own tree.
        (!covers(paths, &dir)).then_some(Target::TreeRow(i))
    }

    /// The folder a drop on entry `i` lands in: a folder's own, or a Desktop row's place's where
    /// it takes writes, as its tree node does.
    pub(crate) fn entry_dir(&self, i: usize) -> Option<PathBuf> {
        if let Some(place) = self.shell_row(i) {
            return writable_dir(&place);
        }
        let it = self.items.get(i)?;
        (it.is_dir && !it.is_link || self.takes_into_zip(it)).then(|| it.path.clone())
    }

    /// Entry `i`'s program when it is a launcher whose command takes files.
    fn file_launcher(&self, i: usize) -> Option<&reprisefs::apps::AppEntry> {
        if self.shell_row(i).is_some() {
            return None;
        }
        match self.items.get(i)?.shortcut.as_deref()? {
            reprisefs::apps::Shortcut::App(app) if app.opens_files() => Some(app),
            _ => None,
        }
    }

    /// Whether entry `i` is a launcher that takes no files or is not allowed to launch yet: it
    /// refuses a drop, so files meant for its program never land beside it.
    fn fileless_launcher(&self, i: usize) -> bool {
        self.shell_row(i).is_none()
            && (self.items.get(i)).is_some_and(|it| {
                it.allow_launching
                    || matches!(it.shortcut.as_deref(), Some(reprisefs::apps::Shortcut::App(app)) if !app.opens_files())
            })
    }

    /// Whether entry `i` is a listed file that is not a zip: a drop on it lands in the folder
    /// shown, as on the background. A zip that takes no files refuses the drop, so files meant
    /// for it never land beside it.
    fn plain_file(&self, i: usize) -> bool {
        self.shell_row(i).is_none()
            && (self.items.get(i))
                .is_some_and(|it| !it.is_dir && it.mime.as_deref() != Some(crate::intozip::ZIP))
    }

    /// The folder a drop on the tree node for `place` lands in; an unmounted drive's node, its
    /// device, takes none.
    fn tree_drop_dir(&self, place: &Place) -> Option<PathBuf> {
        writable_dir(place).filter(|_| self.unmounted_at(place).is_none())
    }

    /// The folder a drop on tab `i` lands in: the open tab's is the view background's, a closed
    /// tab's its place's where it takes writes.
    fn tab_dir(&self, i: usize) -> Option<PathBuf> {
        match i == self.tabs.strip.open {
            true => self.drop_dir(),
            false => self.tree_drop_dir(&self.tabs.list.get(i)?.place),
        }
    }

    /// The breadcrumb segment at (`x`, `y`) while the crumbs show, by its crumb's index.
    fn crumb_at(&self, x: i32, y: i32, ctx: &Ctx) -> Option<usize> {
        let sl = self.shell_layout(ctx).filter(|_| self.focus != crate::Focus::Address)?;
        if !sl.row.address.contains(x, y) {
            return None;
        }
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        let bl = breadcrumb::layout(&self.navrow.crumbs, sl.row.address, &ctx.text, px, &cm);
        match breadcrumb::hit(&self.navrow.crumbs, &bl, x, y) {
            breadcrumb::Hit::Segment(i) => Some(i),
            _ => None,
        }
    }

    /// The folder a drop on crumb `i` lands in: its place's where it takes writes, or a folder of
    /// the compressed folder shown when its zip takes files ([`Explorer::zip_view`]).
    fn crumb_dir(&self, i: usize) -> Option<PathBuf> {
        match self.crumb_places.get(i)? {
            Place::Archive(file, inner) => {
                let (zip, _) = self.zip_view().filter(|(zip, _)| *zip == file.as_path())?;
                Some(crate::place::in_archive(zip, inner))
            }
            place => writable_dir(place),
        }
    }

    fn target_dir(&self, t: &Target) -> Option<PathBuf> {
        match *t {
            Target::Crumb(i) => self.crumb_dir(i),
            Target::Tab(i) => self.tab_dir(i),
            Target::ViewEntry(i) => self.entry_dir(i),
            Target::TreeRow(i) => self
                .tree
                .visible()
                .get(i)
                .and_then(|r| self.place_of(&r.path))
                .and_then(|p| self.tree_drop_dir(&p)),
            Target::TreeBin(_) | Target::Launcher(_) => None,
            Target::Background => self.drop_dir(),
        }
    }

    /// The folder a drop on the view's background lands in: the place's when it takes writes, or
    /// the compressed folder shown of a zip that takes files ([`Explorer::zip_view`]).
    pub(crate) fn drop_dir(&self) -> Option<PathBuf> {
        let zip = self.zip_view().map(|(zip, inner)| crate::place::in_archive(zip, inner));
        writable_dir(&self.place).or(zip)
    }

    /// Whether `paths` may drop into `dir`: not into one of them or what they hold, and none of a
    /// zip's own entries back into it.
    pub(crate) fn takes_drop(&self, paths: &[PathBuf], dir: &Path) -> bool {
        let own =
            self.zip_into(dir).is_some_and(|(zip, _)| paths.iter().any(|p| p.starts_with(&zip)));
        !covers(paths, dir) && !own
    }
}

fn nothing(asks: bool) -> Reply {
    if asks { Reply::answer_drop(None) } else { Reply::redraw() }
}

/// `reply` to a drop, with the action it took when the drag `asks` for it.
fn answered(reply: Reply, asks: bool, action: DragAction) -> Reply {
    match asks {
        true => Reply { answer_drop: Some(Some(action)), ..reply },
        false => reply,
    }
}

fn covers(paths: &[PathBuf], path: &Path) -> bool {
    paths.iter().any(|p| path.starts_with(p))
}

fn writable_dir(place: &Place) -> Option<PathBuf> {
    (!place.read_only()).then(|| place.path()).flatten()
}

#[cfg(test)]
#[path = "drag_tests.rs"]
pub(crate) mod tests;

/// `icon` as `s` device px per logical px, one canvas px each: what a theme scaled to `s` draws.
fn device_px(icon: Canvas, s: i32) -> Canvas {
    let k = icon.scale();
    let (dw, dh) = icon.device_size();
    let flat = icon.at_scale(1);
    if k == s {
        return flat;
    }
    flat.resample_box(dw * s as u32 / k as u32, dh * s as u32 / k as u32)
}
