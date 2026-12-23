//! Move To, Copy To and Extract All through a folder picker (`reprisekit::controls::browsefolder`)
//! over a folder tree of its own; Accept runs the same move or copy a paste does, or extracts.

use crate::dialogs::{Dialog, dialog_key};
use crate::foldertree::{self, Fill, Inputs, Kids};
use crate::place::Place;
use crate::{BTN_LEFT, Explorer};
use repriseapp::BTN_MIDDLE;
use repriseapp::listjob::Job;
use repriseapp::oneshot::{Shown, Step};
use repriseapp::{Ctx, Event, PointerInput, Reply};
use reprisefs::names::Verdict;
use reprisefs::ops::DropOp;
use reprisekit::controls::browsefolder::{self, BrowseFolder};
use reprisekit::controls::form::{self, FocusedEdit, Form};
use reprisekit::controls::msgbox;
use reprisekit::controls::treeview::{self, Style, TreeView};
use reprisekit::pointer::DoubleClick;
use reprisekit::raster::Canvas;
use reprisekit::textedit::keysym;
use reprisekit::tr;
use std::path::{Path, PathBuf};

/// What the picker's Accept does with its items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Move,
    Copy,
    /// The items are archives, each extracted into a folder of its own in the pick.
    Extract,
}

pub struct Browse {
    pub bf: BrowseFolder,
    pub places: foldertree::Places,
    pub items: Vec<PathBuf>,
    pub pick: Pick,
    /// The pick the buttons were last judged for; judging stats the folder, and
    /// every pointer motion ends in [`Explorer::sync_browse_buttons`].
    pub judged: Option<Option<Place>>,
    /// The judging of the pick still being read (a dead mount); both buttons grey until it lands.
    pub judging: Option<Job<(bool, bool)>>,
    /// The walk to the items' folder still being read: the picker shows the Desktop until it
    /// lands, and a row picked by then keeps the pick.
    pub walking: Option<(Place, Job<foldertree::Chain>)>,
    /// Opened nodes whose children are still being read ([`Explorer::refill_browse_node`]).
    pub filling: Vec<Fill>,
    /// A Make New Folder or a rename still on disk (a dead mount); another is ignored until it lands.
    pub making: Option<Making>,
    pub clicks: DoubleClick<Option<browsefolder::Hit>>,
    pub refused: Option<Box<Refused>>,
    /// Copy To Folder... in a compressed folder: the archive and its entries' paths, taken when
    /// the picker opened, which copy out once a folder is picked.
    pub(crate) archive_picks: Option<crate::extracting::Picks>,
}

pub const ERROR: repriseapp::WinId = repriseapp::WinId::named("browse error");
fn rename_error_title() -> String {
    tr!("browse-rename-error-title-error-renaming-file-or-folder")
}
fn make_error_title() -> String {
    tr!("browse-make-error-title-error-creating-folder")
}

/// A picker write on a listing thread, with the children of the node it changed read after it.
pub enum Making {
    /// Make New Folder under the node at `at`, standing for `under`.
    New {
        under: Place,
        at: reprisekit::controls::treeview::Path,
        job: Job<Option<Result<Made, String>>>,
    },
    /// The folder at `from`, the node at `path`, renamed. The click that committed it is
    /// dropped: its release has passed by the time the rename lands.
    Rename {
        from: PathBuf,
        path: reprisekit::controls::treeview::Path,
        job: Job<Renamed>,
    },
}

pub enum Renamed {
    Kept,
    Refused(String),
    /// The new path, the id of the folder there ([`reprisefs::undo::file_id`]), and the children of
    /// the folder holding it.
    Done(PathBuf, Option<reprisefs::undo::FileId>, Kids),
}

/// A folder Make New Folder made: its path, its id ([`reprisefs::undo::file_id`]) and the
/// children of the folder holding it.
type Made = (PathBuf, Option<reprisefs::undo::FileId>, Kids);

/// A picker write that failed, shown in the error box over the picker.
pub struct Refused {
    pub title: String,
    pub text: String,
    /// The node whose rename box OK opens again, and the name it held.
    pub rename: Option<(reprisekit::controls::treeview::Path, String)>,
    /// The error box's form drawn last, which the pointer acts on.
    pub shown: Shown,
}

impl Browse {
    fn picked(&self) -> Option<Place> {
        let path = self.bf.tree.selected.as_deref()?;
        foldertree::place_of(&self.bf.tree, &self.places, path)
    }

    /// The judging of a new pick, Accept's and Make New Folder's, for a listing thread; `None`
    /// when the pick was judged already.
    pub fn judge(&mut self) -> Option<impl FnOnce() -> (bool, bool) + Send + 'static> {
        let pick = self.picked();
        if self.judged.as_ref() == Some(&pick) {
            return None;
        }
        self.judged = Some(pick.clone());
        self.judging = None;
        let (how, items) = (self.pick, self.items.clone());
        Some(move || match &pick {
            Some(p) => (accept_ok(how, &items, p), new_folder_ok(p)),
            None => (false, false),
        })
    }
}

pub fn prompt(pick: Pick, items: &[PathBuf]) -> String {
    let what = match items {
        [one] => format!(
            "'{}'",
            one.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        ),
        many => tr!(
            "browse-prompt-selected-items",
            count = many.len().to_string()
        ),
    };
    let (verb, button) = match pick {
        Pick::Move => ("move", tr!("browse-prompt-move")),
        Pick::Copy => ("copy", tr!("browse-prompt-copy")),
        Pick::Extract => return tr!("browse-prompt-extract", what = what),
    };
    tr!(
        "browse-prompt-pick-the-folder-to-verb-what",
        verb = verb,
        what = what,
        button = button
    )
}

/// A folder the picker can put things in: a place with a directory this process
/// may create entries in ([`reprisefs::ops::can_write`]).
fn writable_dir(place: &Place) -> Option<PathBuf> {
    let dir = (!place.read_only()).then(|| place.path()).flatten()?;
    (dir.is_dir() && reprisefs::ops::can_write(&dir)).then_some(dir)
}

pub fn new_folder_ok(place: &Place) -> bool {
    writable_dir(place).is_some()
}

/// Whether the items can go into `place`: writable, not one of them or below
/// one, and for a move not their own folder. Archives extract into any writable folder.
pub fn accept_ok(pick: Pick, items: &[PathBuf], place: &Place) -> bool {
    let Some(dir) = writable_dir(place) else {
        return false;
    };
    let mv = pick == Pick::Move;
    pick == Pick::Extract
        || (items.iter())
            .all(|it| !dir.starts_with(it) && !(mv && it.parent() == Some(dir.as_path())))
}

/// Where the rename box's `typed` name takes the folder at `from`: `None` when
/// unchanged, `Err` with the reason when refused (`reprisefs::names::verdict`).
pub fn rename_target(from: &Path, typed: &str) -> Option<Result<PathBuf, String>> {
    let dir = from.parent()?;
    let old = from.file_name()?.to_string_lossy().into_owned();
    let existing: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    match reprisefs::names::verdict(&old, typed, &existing) {
        Verdict::Cancel => None,
        Verdict::Refuse(why) => Some(Err(why)),
        Verdict::Rename(name) => Some(Ok(dir.join(name))),
    }
}

/// A new folder in `dir`, with its [`reprisefs::undo::file_id`] read right after it was made.
pub fn make_new_folder(dir: &Path) -> std::io::Result<(PathBuf, Option<reprisefs::undo::FileId>)> {
    let path = reprisefs::ops::unique_path(dir, tr!("new-folder-name"));
    std::fs::create_dir(&path).map_err(|e| reprisefs::netshare::met(dir, e))?;
    let id = reprisefs::undo::file_id(&path);
    Ok((path, id))
}

impl Explorer {
    pub fn open_browse(&mut self, pick: Pick, ctx: &mut Ctx) -> Reply {
        let items = match (pick, &self.place) {
            // A compressed folder's entries, by their paths in its listing, copy out.
            (Pick::Copy, Place::Archive(..)) => self.selection_paths(),
            _ => self.selected_paths(),
        };
        self.browse_items(pick, items, ctx)
    }

    pub fn browse_items(&mut self, pick: Pick, items: Vec<PathBuf>, ctx: &mut Ctx) -> Reply {
        if items.is_empty() {
            return Reply::none();
        }
        let inp = Inputs {
            show_hidden: self.folders.show_hidden,
            drives: &self.drives,
            volumes: &self.volumes,
            shares: &self.shares.shares,
            drive_mounts: &self.drive_mounts,
            portable: &self.portable,
            archives: None,
        };
        let mut tree = TreeView::new(Vec::new(), Style::Picker);
        let mut places = foldertree::Places::default();
        places.px = treeview::icon_px(ctx.forms().controls().text);
        places.targets_only = true;
        foldertree::build(&mut tree, &mut places, &mut ctx.icons);
        // A compressed folder's entries start the walk at the folder holding the archive.
        let first = match self.place.archive_entry(&items[0]) {
            Some((file, _)) => file,
            None => &items[0],
        };
        let here = first.parent().map(Place::from_path);
        let walk_to = here.clone().unwrap_or(Place::Desktop);
        let mut walking = None;
        let chain = foldertree::to_fill(&tree, &places, &walk_to, inp.drive_mounts);
        match self.read_job(ctx, self.chain_reader(&places, chain)) {
            Ok(read) => {
                foldertree::follow_with(
                    &mut tree,
                    &mut places,
                    &walk_to,
                    &inp,
                    &mut ctx.icons,
                    read,
                );
            }
            Err(job) => walking = Some((walk_to, job)),
        }
        let accept = match pick {
            Pick::Move => tr!("browse-items-move"),
            Pick::Copy => tr!("browse-items-copy"),
            Pick::Extract => tr!("browse-items-extract"),
        };
        let archive_picks = (pick == Pick::Copy)
            .then(|| self.archive_picks(&items))
            .flatten();
        let mut b = Browse {
            bf: BrowseFolder::new(prompt(pick, &items), accept, tree),
            places,
            items,
            pick,
            judged: None,
            judging: None,
            walking,
            filling: Vec::new(),
            making: None,
            clicks: DoubleClick::default(),
            refused: None,
            archive_picks,
        };
        if self.keyed {
            b.bf.cue(true);
        }
        self.sync_browse_buttons(&mut b, ctx);
        // The walk stops above a folder the tree does not show (a hidden one); Enter must not send the items there unasked.
        if here.is_none() || b.picked() != here {
            b.bf.set_focus(browsefolder::Focus::Tree);
        }
        let lay = b.bf.layout(
            &self.dialog_text,
            self.forms.fonts.size_px,
            &self.forms.controls(),
        );
        b.bf.tree.follow(&lay.tree);
        self.raise(Dialog::Browse(b))
    }

    pub fn browse_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::Browse(mut b)) = self.take_up_if(|d| matches!(d, Dialog::Browse(_)))
        else {
            return Reply::none();
        };
        let mut clip = Reply::none();
        match &ev {
            Event::Key(_) => {
                let focused = (b.bf.tree.edit.as_ref()).map(|(_, ed)| FocusedEdit::Line(ed));
                clip = repriseapp::keys::form_clipboard(focused, &ev);
                if clip.paste {
                    b.bf.ask_paste();
                }
            }
            Event::KeyUp(k) if keysym::is_shift(k.sym) => {
                repriseapp::keys::note_pick(b.bf.settle_pick());
            }
            Event::Pasted(text) | Event::PastedPrimary(text) => {
                let reply = match b.bf.paste(text) {
                    true => Reply::redraw(),
                    false => Reply::none(),
                };
                return self.put_back_picker(b, reply);
            }
            _ => {}
        }
        let lay = b.bf.layout(
            &self.dialog_text,
            self.forms.fonts.size_px,
            &self.forms.controls(),
        );
        let press = match ev {
            Event::Pointer(
                p @ PointerInput::Press {
                    button: BTN_LEFT, ..
                },
            ) if b.bf.tree.edit.is_some() => Some(p),
            _ => None,
        };
        let cued = match &ev {
            Event::Key(k) => {
                b.bf.cue(k.mods.alt || matches!(k.sym, keysym::ALT_L | keysym::ALT_R))
            }
            _ => false,
        };
        let out = match ev {
            Event::Key(k) => match dialog_key(&k) {
                Some(key) => b.bf.key(&lay, key),
                None => browsefolder::Event::None,
            },
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                ..
            }) if b.bf.tree.edit.is_some() => {
                let hit = b.bf.hit(&lay, x, y);
                b.bf.click(&lay, hit)
            }
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                time,
                ..
            }) => {
                let hit = b.bf.hit(&lay, x, y);
                let double = b.clicks.press(hit, ctx.theme.metrics.click(x, y, time));
                if double {
                    b.bf.double_click(&lay, hit)
                } else {
                    b.bf.click(&lay, hit)
                }
            }
            Event::Pointer(PointerInput::Motion { x, y }) => {
                b.bf.motion(&lay, &self.dialog_text, self.forms.fonts.size_px, x, y)
            }
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: BTN_MIDDLE,
                ..
            }) => {
                let px = self.forms.fonts.size_px;
                match b.bf.middle_press(&lay, &self.dialog_text, px, x, y) {
                    true => {
                        repriseapp::keys::note_paste_primary();
                        browsefolder::Event::Redraw
                    }
                    false => browsefolder::Event::None,
                }
            }
            Event::Pointer(PointerInput::Release { button, .. }) => {
                if button == BTN_LEFT {
                    repriseapp::keys::note_pick(b.bf.settle_pick());
                }
                b.bf.release()
            }
            Event::Pointer(PointerInput::Leave) => b.bf.leave(),
            Event::Pointer(PointerInput::Scroll { x, y, rows }) => b.bf.wheel(&lay, x, y, rows),
            Event::Blink if b.bf.tree.edit.is_some() => browsefolder::Event::Redraw,
            Event::Resized => {
                b.bf.set_size(
                    ctx.size,
                    &self.dialog_text,
                    self.forms.fonts.size_px,
                    &self.forms.controls(),
                );
                browsefolder::Event::Redraw
            }
            _ => browsefolder::Event::None,
        };
        let reply = match out {
            browsefolder::Event::None if cued => Reply::redraw(),
            browsefolder::Event::None => Reply::none(),
            browsefolder::Event::Redraw | browsefolder::Event::Selected(_) => Reply::redraw(),
            browsefolder::Event::Expand(p) => {
                if let Some(place) = foldertree::place_of(&b.bf.tree, &b.places, &p) {
                    self.fill_browse_node(&mut b, place, p, ctx);
                }
                Reply::redraw()
            }
            browsefolder::Event::NewFolder(_) | browsefolder::Event::Rename(..)
                if b.making.is_some() =>
            {
                return self.put_back_then(b, Reply::redraw(), press, ctx);
            }
            browsefolder::Event::NewFolder(p) => {
                let Some(place) = foldertree::place_of(&b.bf.tree, &b.places, &p) else {
                    return self.put_back_picker(b, Reply::none());
                };
                let kids = self.kids_reader_in(&b.bf.tree, &b.places, &p, place.clone());
                let at = place.clone();
                let make = move || {
                    let dir = writable_dir(&at)?;
                    Some(match make_new_folder(&dir) {
                        Ok((made, id)) => Ok((made, id, kids())),
                        Err(e) => Err(tr!(
                            "browse-event-cannot-create-new-folder-e",
                            e = e.to_string()
                        )),
                    })
                };
                match self.read_job(ctx, make) {
                    Ok(made) => return self.new_folder_landed(b, &place, &p, made, ctx),
                    Err(job) => {
                        b.making = Some(Making::New {
                            under: place,
                            at: p,
                            job,
                        });
                        Reply::redraw()
                    }
                }
            }
            browsefolder::Event::Rename(p, typed) => {
                let Some(from) = foldertree::place_of(&b.bf.tree, &b.places, &p)
                    .and_then(|pl| pl.path())
                    .filter(|_| p.len() > 1)
                else {
                    return self.put_back_then(b, Reply::redraw(), press, ctx);
                };
                let parent = &p[..p.len() - 1];
                let Some(holder) = foldertree::place_of(&b.bf.tree, &b.places, parent) else {
                    return self.put_back_then(b, Reply::redraw(), press, ctx);
                };
                let kids = self.kids_reader_in(&b.bf.tree, &b.places, parent, holder);
                let at = from.clone();
                let rename = move || {
                    let old = at
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    match rename_target(&at, &typed) {
                        None => Renamed::Kept,
                        Some(Err(why)) => Renamed::Refused(why),
                        Some(Ok(to)) => match reprisefs::hidden::rename(&at, &to) {
                            Ok(()) => {
                                let id = reprisefs::undo::file_id(&to);
                                Renamed::Done(to, id, kids())
                            }
                            Err(e) => {
                                let e = reprisefs::netshare::met(&at, e);
                                Renamed::Refused(reprisefs::names::failed_text(&old, &e))
                            }
                        },
                    }
                };
                match self.read_job(ctx, rename) {
                    Ok(done) => {
                        let taken = self.renamed(&mut b, &from, p, done, ctx);
                        let press = press.filter(|_| taken.is_some());
                        let reply = Reply::redraw_all().and(taken.unwrap_or_default());
                        return self.put_back_then(b, reply, press, ctx);
                    }
                    Err(job) => {
                        b.making = Some(Making::Rename { from, path: p, job });
                        return self.put_back_picker(b, Reply::redraw());
                    }
                }
            }
            browsefolder::Event::Accept(p) => {
                let dir = foldertree::place_of(&b.bf.tree, &b.places, &p).and_then(|pl| pl.path());
                let Some(dir) = dir else {
                    return self.put_back_picker(b, Reply::none());
                };
                if let Some(picks) = b.archive_picks.take() {
                    self.browse_left.extend(b.making);
                    let then = crate::extracting::Then::Into(dir);
                    return self.copy_out(picks, then, ctx).and(Reply::redraw_all());
                }
                let op = match b.pick {
                    Pick::Move => DropOp::Move,
                    Pick::Copy => DropOp::Copy,
                    Pick::Extract => {
                        self.browse_left.extend(b.making);
                        self.extract_into(b.items, dir, ctx);
                        return Reply::redraw_all();
                    }
                };
                self.put_all(&b.items, &dir, &|_| Some(op), true, ctx);
                self.browse_left.extend(b.making);
                return Reply::redraw_all();
            }
            browsefolder::Event::Cancel => return self.dismiss(Dialog::Browse(b), ctx),
            browsefolder::Event::Resize => Reply::resize(),
        };
        // A click opens a row as it picks it without a `Selected`, so every event re-checks the pick.
        self.sync_browse_buttons(&mut b, ctx);
        self.put_back_picker(b, reply.with_clipboard(clip))
    }

    /// Shows the folder Make New Folder made under the node at `at`, standing for `under`, in its
    /// rename box, or the error.
    fn new_folder_landed(
        &mut self,
        mut b: Browse,
        under: &Place,
        at: &[usize],
        made: Option<Result<Made, String>>,
        ctx: &mut Ctx,
    ) -> Reply {
        let (made, id, kids) = match made {
            None => return self.put_back_picker(b, Reply::none()),
            Some(Ok(made)) => made,
            Some(Err(text)) => {
                self.wear_error_icon(ctx);
                b.refused = Some(Box::new(Refused {
                    title: make_error_title(),
                    text,
                    rename: None,
                    shown: Shown::default(),
                }));
                return self.put_back_picker(b, Reply::redraw_all());
            }
        };
        let inp = Inputs {
            show_hidden: self.folders.show_hidden,
            drives: &self.drives,
            volumes: &self.volumes,
            shares: &self.shares.shares,
            drive_mounts: &self.drive_mounts,
            portable: &self.portable,
            archives: None,
        };
        if let Some(p) = foldertree::landing(&b.bf.tree, &b.places, under, at) {
            foldertree::fill_with(
                &mut b.bf.tree,
                &mut b.places,
                p.clone(),
                kids,
                &inp,
                &mut ctx.icons,
            );
            if let Some(n) = b.bf.tree.node_mut(&p) {
                n.expanded = n.has_children;
            }
            self.refill_browse_in(&mut b, under, Some(p.as_slice()), ctx);
            let name = made.file_name().map(|n| n.to_string_lossy().into_owned());
            let row = b.bf.tree.node(&p).and_then(|n| {
                n.children
                    .iter()
                    .position(|c| Some(&c.label) == name.as_ref())
            });
            if let Some(i) = row {
                let lay = b.bf.layout(
                    &self.dialog_text,
                    self.forms.fonts.size_px,
                    &self.forms.controls(),
                );
                b.bf.new_folder_made([p.as_slice(), &[i]].concat(), &lay);
            }
        }
        self.new_folder_made(under, made, id, ctx);
        self.sync_browse_buttons(&mut b, ctx);
        self.put_back_picker(b, Reply::redraw_all())
    }

    fn new_folder_made(
        &mut self,
        under: &Place,
        made: PathBuf,
        id: Option<reprisefs::undo::FileId>,
        ctx: &mut Ctx,
    ) {
        self.refill_tree_node(under, ctx);
        let made = reprisefs::undo::Undoable::New(made, id);
        self.record_undos(ctx, move |undos| undos.push(made));
    }

    /// Lands the picker writes its Cancel or Accept left on disk ([`Explorer::browse_left`]): their
    /// undo entries and the Folders pane. Some when one did, with what a view moved by a rename
    /// replies.
    fn take_browse_left(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let mut landed = false;
        let mut reply = Reply::none();
        for making in std::mem::take(&mut self.browse_left) {
            match making {
                Making::New { under, at, job } => match job.take() {
                    Some(Some(Ok((made, id, _)))) => self.new_folder_made(&under, made, id, ctx),
                    Some(Some(Err(text))) => log::warn!("explorer: {text}"),
                    Some(None) => {}
                    None => {
                        self.browse_left.push(Making::New { under, at, job });
                        continue;
                    }
                },
                Making::Rename { from, path, job } => match job.take() {
                    Some(Renamed::Done(to, id, _)) => {
                        if let Some(moved) = self.after_rename(&from, &to, id, ctx) {
                            reply = reply.and(moved);
                        }
                    }
                    Some(Renamed::Refused(text)) => {
                        log::warn!("explorer: naming {} failed: {text}", from.display())
                    }
                    Some(Renamed::Kept) => {}
                    None => {
                        self.browse_left.push(Making::Rename { from, path, job });
                        continue;
                    }
                },
            }
            landed = true;
        }
        landed.then_some(reply)
    }

    /// Picks the folder renamed from `from` (the node at `path` when asked) under its new name,
    /// or keeps the refusal for the error box; None for a refusal, else what a view the rename
    /// moved replies.
    fn renamed(
        &mut self,
        b: &mut Browse,
        from: &Path,
        path: reprisekit::controls::treeview::Path,
        done: Renamed,
        ctx: &mut Ctx,
    ) -> Option<Reply> {
        let old = from
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (to, id, kids) = match done {
            Renamed::Kept => return Some(Reply::none()),
            Renamed::Refused(text) => {
                log::warn!("explorer: naming {} failed: {text}", from.display());
                self.wear_error_icon(ctx);
                b.refused = Some(Box::new(Refused {
                    title: rename_error_title(),
                    text,
                    rename: Some((path, old)),
                    shown: Shown::default(),
                }));
                return None;
            }
            Renamed::Done(to, id, kids) => (to, id, kids),
        };
        let inp = Inputs {
            show_hidden: self.folders.show_hidden,
            drives: &self.drives,
            volumes: &self.volumes,
            shares: &self.shares.shares,
            drive_mounts: &self.drive_mounts,
            portable: &self.portable,
            archives: None,
        };
        let holder = to.parent().map(Place::from_path);
        let up = path.split_last().map(|(_, up)| up);
        let parent = (holder.as_ref().zip(up))
            .and_then(|(h, up)| foldertree::landing(&b.bf.tree, &b.places, h, up))
            .or_else(|| up.map(<[usize]>::to_vec));
        if let Some(parent) = parent {
            foldertree::fill_with(
                &mut b.bf.tree,
                &mut b.places,
                parent.clone(),
                kids,
                &inp,
                &mut ctx.icons,
            );
            if let Some(holder) = &holder {
                self.refill_browse_in(b, holder, Some(parent.as_slice()), ctx);
            }
            let name = to.file_name().map(|n| n.to_string_lossy().into_owned());
            let row = b.bf.tree.node(&parent).and_then(|n| {
                n.children
                    .iter()
                    .position(|c| Some(&c.label) == name.as_ref())
            });
            if let Some(i) = row {
                b.bf.tree.selected = Some([parent.as_slice(), &[i]].concat());
                let lay = b.bf.layout(
                    &self.dialog_text,
                    self.forms.fonts.size_px,
                    &self.forms.controls(),
                );
                b.bf.tree.follow(&lay.tree);
            }
        }
        let moved = self.after_rename(from, &to, id, ctx);
        self.sync_browse_buttons(b, ctx);
        Some(moved.unwrap_or_default())
    }

    /// Judges the picker's buttons for a new pick on a listing thread ([`Browse::judge`]).
    pub(crate) fn sync_browse_buttons(&self, b: &mut Browse, ctx: &Ctx) {
        let Some(read) = b.judge() else {
            return;
        };
        match self.read_job(ctx, read) {
            Ok((accept, new_folder)) => b.bf.set_enabled(accept, new_folder),
            Err(job) => {
                b.bf.set_enabled(false, false);
                b.judging = Some(job);
            }
        }
    }

    /// Reads the picker's node standing for `place` again when it was opened, as
    /// [`Explorer::refill_tree_node`] does for the Folders tree. True when the node was filled
    /// at once; a late read lands through [`Explorer::take_browse`].
    pub(crate) fn refill_browse_node(&mut self, place: &Place, ctx: &mut Ctx) -> bool {
        let Some(Dialog::Browse(mut b)) = self.take_up_if(|d| matches!(d, Dialog::Browse(_)))
        else {
            return false;
        };
        let filled = self.refill_browse_in(&mut b, place, None, ctx);
        self.put_back(Dialog::Browse(b));
        filled
    }

    /// [`Explorer::refill_browse_node`] on the picker taken out, leaving out the node at `filled`,
    /// which the caller filled itself.
    fn refill_browse_in(
        &self,
        b: &mut Browse,
        place: &Place,
        filled: Option<&[usize]>,
        ctx: &mut Ctx,
    ) -> bool {
        let skip = filled;
        let mut filled = false;
        for (at, place) in foldertree::refill_paths(&b.bf.tree, &b.places, place) {
            if skip == Some(at.as_slice()) {
                continue;
            }
            if let Some(f) = b.filling.iter_mut().find(|f| f.is(&place, &at)) {
                f.again = true;
                continue;
            }
            filled |= self.fill_browse_node(b, place, at, ctx);
        }
        filled
    }

    /// Reads the children of the picker's node at `path`, standing for `place`: true when they
    /// filled it at once, else they land through [`Explorer::take_browse`].
    fn fill_browse_node(
        &self,
        b: &mut Browse,
        place: Place,
        path: Vec<usize>,
        ctx: &mut Ctx,
    ) -> bool {
        if b.filling.iter().any(|f| f.is(&place, &path)) {
            return false;
        }
        let read = self.kids_reader_in(&b.bf.tree, &b.places, &path, place.clone());
        match self.read_job(ctx, read) {
            Ok(kids) => {
                let inp = Inputs {
                    show_hidden: self.folders.show_hidden,
                    drives: &self.drives,
                    volumes: &self.volumes,
                    shares: &self.shares.shares,
                    drive_mounts: &self.drive_mounts,
                    portable: &self.portable,
                    archives: None,
                };
                foldertree::fill_with(
                    &mut b.bf.tree,
                    &mut b.places,
                    path,
                    kids,
                    &inp,
                    &mut ctx.icons,
                );
                true
            }
            Err(job) => {
                b.filling.push(Fill::new(place, path, job));
                false
            }
        }
    }

    /// Takes the picker's reads that landed after their wait: the walk to the items' folder,
    /// opened nodes, the pick's judging and a Make New Folder or rename, a closed picker's too.
    /// Some when one did, with what a view moved by a rename replies.
    pub(crate) fn take_browse(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let left = self.take_browse_left(ctx);
        let Some(Dialog::Browse(mut b)) = self.take_up_if(|d| matches!(d, Dialog::Browse(_)))
        else {
            return left;
        };
        let inp = Inputs {
            show_hidden: self.folders.show_hidden,
            drives: &self.drives,
            volumes: &self.volumes,
            shares: &self.shares.shares,
            drive_mounts: &self.drive_mounts,
            portable: &self.portable,
            archives: None,
        };
        let mut landed = left.is_some();
        let mut reply = left.unwrap_or_default();
        if let Some(read) = b.walking.as_ref().and_then(|(_, job)| job.take())
            && let Some((here, _)) = b.walking.take()
        {
            if b.bf.tree.selected.as_deref() == Some(&[0]) {
                foldertree::follow_with(
                    &mut b.bf.tree,
                    &mut b.places,
                    &here,
                    &inp,
                    &mut ctx.icons,
                    read,
                );
                let lay = b.bf.layout(
                    &self.dialog_text,
                    self.forms.fonts.size_px,
                    &self.forms.controls(),
                );
                b.bf.tree.follow(&lay.tree);
            }
            landed = true;
        }
        let mut done = Vec::new();
        b.filling.retain(|f| match f.job.take() {
            Some(kids) => {
                done.push((f.place.clone(), f.at.clone(), kids, f.again));
                false
            }
            None => true,
        });
        for (place, at, kids, again) in done {
            if let Some(path) = foldertree::landing(&b.bf.tree, &b.places, &place, &at) {
                foldertree::fill_with(
                    &mut b.bf.tree,
                    &mut b.places,
                    path.clone(),
                    kids,
                    &inp,
                    &mut ctx.icons,
                );
                if again {
                    self.fill_browse_node(&mut b, place, path, ctx);
                }
            }
            landed = true;
        }
        self.sync_browse_buttons(&mut b, ctx);
        if let Some((accept, new_folder)) = b.judging.as_ref().and_then(Job::take) {
            b.judging = None;
            b.bf.set_enabled(accept, new_folder);
            landed = true;
        }
        match b.making.take() {
            Some(Making::New { under, at, job }) => match job.take() {
                Some(made) => {
                    self.new_folder_landed(b, &under, &at, made, ctx);
                    return Some(reply);
                }
                None => b.making = Some(Making::New { under, at, job }),
            },
            Some(Making::Rename { from, path, job }) => match job.take() {
                Some(done) => {
                    if let Some(moved) = self.renamed(&mut b, &from, path, done, ctx) {
                        reply = reply.and(moved);
                    }
                    self.put_back(Dialog::Browse(b));
                    return Some(reply);
                }
                None => b.making = Some(Making::Rename { from, path, job }),
            },
            None => {}
        }
        self.put_back(Dialog::Browse(b));
        landed.then_some(reply)
    }

    fn refused_up(&self) -> Option<&Refused> {
        let Some(Dialog::Browse(b)) = self.dialogs.up() else {
            return None;
        };
        b.refused.as_deref()
    }

    pub fn browse_error_fields(&self) -> Option<msgbox::Fields> {
        let r = self.refused_up()?;
        Some(msgbox::Fields {
            text: r.text.clone(),
            icon: self.error_icon(),
            buttons: vec![reprisekit::kit_tr!("ok")],
            default: 0,
            min_w: repriseapp::caption_fit(&r.title),
            max_w: repriseapp::dialog_max_w(),
            max_h: repriseapp::dialog_max_h(),
            ..Default::default()
        })
    }

    fn browse_error_form(&self) -> Option<Form> {
        let f = self.browse_error_fields()?;
        let (px, u) = (self.forms.fonts.size_px, self.forms.text);
        Some(self.built(msgbox::form(&f, &self.dialog_text, px, u)))
    }

    pub fn browse_error_event(&mut self, ev: Event) -> Reply {
        let out = match ev {
            Event::CloseRequest => form::Event::Cancel,
            Event::Key(k) => match (dialog_key(&k), self.browse_error_form()) {
                (Some(key), Some(mut f)) => f.key(key),
                _ => return Reply::none(),
            },
            Event::Pointer(_) | Event::Blink => {
                let (Some(f), Some(r)) = (self.browse_error_form(), self.refused_up()) else {
                    return Reply::none();
                };
                let text = &self.dialog_text;
                match repriseapp::oneshot::event(&ev, text, &self.forms, &r.shown, || f.clone()) {
                    Step::Out(out) => out,
                    Step::Redraw => return Reply::redraw(),
                    Step::None | Step::Closed => return Reply::none(),
                }
            }
            _ => return Reply::none(),
        };
        let closed = match out {
            form::Event::Cancel | form::Event::Default => true,
            form::Event::Pressed(id) => id == msgbox::OK,
            _ => false,
        };
        if !closed {
            return Reply::redraw();
        }
        if let Some(Dialog::Browse(b)) = self.dialogs.up_mut()
            && let Some((path, name)) = b.refused.take().and_then(|r| r.rename)
        {
            b.bf.reopen_edit(path, &name);
        }
        Reply::redraw_all()
    }

    pub fn draw_browse_error(&self, c: &mut Canvas, ctx: &Ctx) {
        c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
        if let (Some(f), Some(r)) = (self.browse_error_form(), self.refused_up()) {
            r.shown.show(f, |f| self.draw_form(c, f));
        }
    }

    pub fn access_browse_error(&self, tree: &mut reprisekit::access::Tree) {
        if let Some(f) = self.browse_error_form() {
            let px = self.forms.fonts.size_px;
            repriseapp::oneshot::access_box(&f, tree, &self.dialog_text, px);
        }
    }

    fn put_back_picker(&mut self, b: Browse, reply: Reply) -> Reply {
        self.put_back(Dialog::Browse(b));
        reply
    }

    fn put_back_then(
        &mut self,
        b: Browse,
        reply: Reply,
        press: Option<PointerInput>,
        ctx: &mut Ctx,
    ) -> Reply {
        let reply = self.put_back_picker(b, reply);
        let Some(p) = press else {
            return reply;
        };
        let again = self.browse_event(Event::Pointer(p), ctx);
        Reply {
            redraw: reply.redraw || again.redraw,
            redraw_all: reply.redraw_all || again.redraw_all,
            ..again
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let t = std::env::temp_dir().join(format!("reprise-browse-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(t.join("sub/deeper")).unwrap();
        std::fs::write(t.join("a.txt"), "").unwrap();
        t
    }

    #[test]
    fn prompts_name_one_item_or_count_several() {
        assert_eq!(
            prompt(Pick::Move, &[PathBuf::from("/x/a.txt")]),
            "Pick the folder to move 'a.txt' to, then click Move."
        );
        assert_eq!(
            prompt(Pick::Copy, &[PathBuf::from("/x/a"), PathBuf::from("/x/b")]),
            "Pick the folder to copy the 2 selected items to, then click Copy."
        );
    }

    #[test]
    fn accept_rules_moving_home_or_inside_itself_is_greyed() {
        let t = dir("rules");
        let file = [t.join("a.txt")];
        let folder = [t.join("sub")];
        assert!(
            !accept_ok(Pick::Move, &file, &Place::Folder(t.clone())),
            "a move into its own folder does nothing"
        );
        assert!(
            accept_ok(Pick::Copy, &file, &Place::Folder(t.clone())),
            "a copy there makes Copy of"
        );
        assert!(accept_ok(Pick::Move, &file, &Place::Folder(t.join("sub"))));
        assert!(
            !accept_ok(Pick::Move, &folder, &Place::Folder(t.join("sub"))),
            "into itself"
        );
        assert!(
            !accept_ok(Pick::Copy, &folder, &Place::Folder(t.join("sub/deeper"))),
            "below itself"
        );
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn accept_rules_grey_places_and_read_only() {
        let file = [PathBuf::from("/tmp/a.txt")];
        for p in [Place::Computer, Place::RecycleBin] {
            assert!(!accept_ok(Pick::Move, &file, &p), "{p:?}");
            assert!(!new_folder_ok(&p), "{p:?}");
        }
        assert!(
            !accept_ok(Pick::Copy, &file, &Place::Folder(PathBuf::from("/proc"))),
            "/proc has no write bit"
        );
        assert!(!new_folder_ok(&Place::Folder(PathBuf::from("/proc"))));
    }

    #[test]
    fn folders_the_process_cannot_write_grey_both_buttons() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let shut = t.path().join("shut");
        std::fs::create_dir(&shut).unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o555)).unwrap();
        let file = [t.path().join("a.txt")];
        let judged: Vec<_> = [shut.clone(), PathBuf::from("/usr")]
            .into_iter()
            .map(|d| {
                let place = Place::Folder(d.clone());
                (
                    d,
                    accept_ok(Pick::Copy, &file, &place),
                    new_folder_ok(&place),
                )
            })
            .collect();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
        if std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(t.path()).unwrap()) == 0 {
            return;
        }
        for (d, accept, new_folder) in judged {
            assert!(!accept, "Copy is greyed on {}", d.display());
            assert!(!new_folder, "Make New Folder is greyed on {}", d.display());
        }
    }

    #[test]
    fn the_buttons_are_judged_once_per_pick() {
        use reprisekit::controls::treeview::Node;
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let (one, two) = (t.path().join("one"), t.path().join("two"));
        for d in [&one, &two] {
            std::fs::create_dir(d).unwrap();
        }
        let mut tree = TreeView::new(
            vec![Node::new("one", false), Node::new("two", false)],
            Style::Picker,
        );
        tree.roots[1].id = 1;
        tree.selected = Some(vec![0]);
        let mut b = Browse {
            bf: BrowseFolder::new(String::new(), "Copy".into(), tree),
            places: vec![Place::Folder(one.clone()), Place::Folder(two.clone())].into(),
            items: vec![t.path().join("a.txt")],
            pick: Pick::Copy,
            judged: None,
            judging: None,
            walking: None,
            filling: Vec::new(),
            making: None,
            clicks: DoubleClick::default(),
            refused: None,
            archive_picks: None,
        };
        let judge = |b: &mut Browse| {
            if let Some(read) = b.judge() {
                let (accept, new_folder) = read();
                b.bf.set_enabled(accept, new_folder);
            }
        };
        judge(&mut b);
        assert!(b.bf.accept_enabled, "one is writable");
        for d in [&one, &two] {
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o555)).unwrap();
        }
        judge(&mut b);
        let kept = b.bf.accept_enabled;
        b.bf.tree.selected = Some(vec![1]);
        judge(&mut b);
        let two_judged = b.bf.accept_enabled;
        for d in [&one, &two] {
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        if std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(t.path()).unwrap()) == 0 {
            return;
        }
        assert!(kept, "the same pick is not judged again");
        assert!(!two_judged, "a new pick is judged");
    }

    #[test]
    fn make_new_folder_numbers_past_taken_names() {
        let t = dir("newfolder");
        let (a, _) = make_new_folder(&t).unwrap();
        let (b, _) = make_new_folder(&t).unwrap();
        assert_eq!(a, t.join("New Folder"));
        assert_eq!(b, t.join("New Folder (2)"));
        assert!(b.is_dir());
        std::fs::remove_dir_all(&t).ok();
    }
}
