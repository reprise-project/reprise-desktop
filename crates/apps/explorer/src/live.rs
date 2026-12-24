//! Off-loop arrivals (thumbnail worker answers, folder watch flag) and the
//! timer-driven infotip.
//!
//! `Event::Wake` drains the arrivals ([`Explorer::wake`]); `Event::Tick`,
//! requested while a hover waits, shows the tip ([`Explorer::tip_tick`]).

use crate::foldertree;
use crate::place::Place;
use crate::window;
use crate::{Explorer, Focus, HoverOn, Tip};
use repriseapp::keys::form_clipboard;
use repriseapp::{Ctx, Event, KeyInput, PointerInput, Reply};
use reprisefs::listing::Item;
use reprisekit::controls::form::FocusedEdit;
use reprisekit::controls::shellview::{self, Mode};
use reprisekit::controls::{taskpane, toolbar, treeview};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

pub const HOVER: Duration = Duration::from_millis(900);
/// How long the pointer rests on an entry before single-click mode selects it.
pub const POINT: Duration = Duration::from_millis(reprisekit::pointer::POINT_MS);

/// What [`Explorer::follow_gone`] asks of the file system: the nearest folder at or above the
/// gone one, whether that is a mount point, and the folders above the old place that still exist,
/// nearest first.
pub(crate) struct Gone {
    nearest: Option<PathBuf>,
    mounted: bool,
    above: Vec<PathBuf>,
}

/// The thread reading the hovered folder's tip ([`window::folder_tip_lines`]).
/// Dropping it sets the stop flag; the window does not wait for it on close.
pub struct TipWalk {
    pub(crate) path: PathBuf,
    pub(crate) stop: Arc<AtomicBool>,
    rx: Option<Receiver<Vec<String>>>,
}

impl Drop for TipWalk {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Explorer {
    /// Entry point for keys: drops the infotip before acting on the key. The address completion
    /// closes once the key takes the focus off the field.
    pub fn key(&mut self, k: KeyInput, ctx: &mut Ctx) -> Reply {
        self.follow_look(ctx);
        let tipped = self.hide_tip();
        let completing = self.address.combo.completing();
        let field = self.text_field().map(FocusedEdit::Line);
        let clip = form_clipboard(field, &Event::Key(k.clone()));
        if clip.paste {
            self.ask_paste();
        }
        let mut reply = self.key_inner(k, ctx).with_clipboard(clip);
        if self.focus != Focus::Address {
            self.address.combo.close_completion();
        }
        self.sync_nav_row();
        // Typing that closed the list named its place.
        let closed = completing && !self.address.combo.completing();
        reply.redraw |= tipped || (closed && reply.changed.is_empty());
        reply
    }

    pub fn pointer(&mut self, p: PointerInput, ctx: &mut Ctx) -> Reply {
        self.follow_look(ctx);
        self.status.grip = !ctx.maximized;
        let tipped = !matches!(p, PointerInput::Motion { .. }) && self.hide_tip();
        let completing = self.address.combo.completing();
        let mut reply = self.pointer_inner(p, ctx);
        self.sync_nav_row();
        reply.redraw |= tipped || (completing && !self.address.combo.completing());
        reply.tick |= self.tip_pending(ctx);
        reply
    }

    /// The closed window's view stops: its watches, thumbnails, listing and Folders reads and
    /// search end, and nothing lists it again ([`Explorer::show`]) while its work or a Properties
    /// sheet keeps the process.
    pub(crate) fn stop_view(&mut self) {
        (self.watch, self.tree_watch, self.going) = (None, None, None);
        self.filling.clear();
        self.generation += 1;
        self.thumbs.cancel_all(self.generation);
        if let Some(r) = self.reading.take() {
            self.leave(r);
        }
        self.search.cancel();
        self.search_job = None;
    }

    /// The AppImages near the view whose rows wear no icon of their own yet: a thumbnail made of one
    /// holds it ([`reprisefs::appimage::icon_file`]). One whose thumbnail landed is not asked again.
    fn bare_appimages(&self, ctx: &Ctx) -> Vec<PathBuf> {
        if !self.items.iter().any(reprisefs::appimage::is) {
            return Vec::new();
        }
        let near = shellview::near_view(&self.view_layout(self.layout(ctx).view, ctx));
        (near.into_iter())
            .filter(|&i| self.bare_appimage(i))
            .filter_map(|i| self.items.get(i))
            .filter(|it| {
                it.thumbnailable() && !self.icons_made.contains(&(it.path.clone(), it.modified))
            })
            .map(|it| it.path.clone())
            .collect()
    }

    fn bare_appimage(&self, i: usize) -> bool {
        self.items.get(i).is_some_and(reprisefs::appimage::is)
            && matches!(self.looks.own.get(i), Some(None))
    }

    /// Whether the archive `file` is a zip by its name.
    fn is_zip(&self, file: &Path) -> bool {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        self.globs.mime_of_name(&name).as_deref() == Some(crate::intozip::ZIP)
    }

    /// In Thumbnails and Tiles, queues the files ([`Item::thumbnailable`]) near the view
    /// ([`shellview::near_view`]), nearest first, and in Thumbnails the folders with a picture.
    /// Thumbnails asks for those without a thumbnail at the window's scale (one made at another
    /// shows until its replacement arrives), Tiles for those without one at its icon size.
    /// Requests for entries that left the view are forgotten, and in another view all
    /// but the details pane's and the AppImages' ([`Explorer::bare_appimages`]). In a compressed
    /// folder only a zip's pictures up to [`HELD_MAX`](repriseapp::thumbs::HELD_MAX) are asked for:
    /// another archive reads through all that lies before a picture. A closed window asks for none.
    pub fn request_thumbs(&mut self, ctx: &Ctx) {
        if self.closing {
            return;
        }
        self.fit_thumbs();
        let zip = match &self.place {
            Place::Archive(file, _) => Some((file.clone(), self.is_zip(file))),
            _ => None,
        };
        if !(self.sv.mode.frames() || self.sv.mode == Mode::Tiles)
            || matches!(zip, Some((_, false)))
        {
            let bare = match self.place {
                Place::Archive(..) => Vec::new(),
                _ => self.bare_appimages(ctx),
            };
            let keep = |p: &Path| bare.iter().any(|b| b == p);
            (self.thumbs).retain(|p, _| self.selected_thumb.as_deref() == Some(p) || keep(p));
            for path in bare {
                self.thumbs
                    .request(path, self.generation, ctx.icons.scale());
            }
            self.thumbs.follow_thumbnailers();
            return;
        }
        let scale = ctx.icons.scale();
        let near = shellview::near_view(&self.view_layout(self.layout(ctx).view, ctx));
        let thumbnails = self.sv.mode.frames();
        let wanted: Vec<PathBuf> = (near.into_iter())
            .filter_map(|i| {
                let (it, e) = (self.items.get(i)?, self.sv.entries.get(i)?);
                let path = match self.pictures.get(&it.path) {
                    Some(picture) if it.is_dir => thumbnails.then(|| picture.clone())?,
                    _ if zip.is_some() => (it.is_image()
                        && it.size <= repriseapp::thumbs::HELD_MAX)
                        .then(|| it.path.clone())?,
                    _ => it.thumbnailable().then(|| it.path.clone())?,
                };
                let needed = match thumbnails {
                    true => e.thumb.as_ref().is_none_or(|t| t.scale() != scale),
                    false if it.is_dir => false,
                    false => e.tile.as_ref().is_none_or(|t| t.scale() != scale),
                };
                needed.then_some(path)
            })
            .collect();
        let keep: HashSet<&Path> = (wanted.iter().chain(&self.selected_thumb))
            .map(PathBuf::as_path)
            .collect();
        self.thumbs.retain(|p, s| s == scale && keep.contains(p));
        for path in wanted {
            let Some((archive, _)) = &zip else {
                self.thumbs.request(path, self.generation, scale);
                continue;
            };
            let size = (self.item_index.get(&path)).map_or(0, |&i| self.items[i].size);
            let Ok(entry) = path.strip_prefix(archive).map(Path::to_path_buf) else {
                continue;
            };
            let held = repriseapp::thumbs::Held {
                archive: archive.clone(),
                entry,
                listings: self.archives.clone(),
                size,
            };
            (self.thumbs).request_held(path, held, self.generation, scale);
        }
        self.thumbs.follow_thumbnailers();
    }

    /// Thumbnails come at the view's size from here on.
    pub(crate) fn fit_thumbs(&mut self) {
        self.thumbs.set_side(self.sv.mode.thumb_px());
    }

    /// Asks again for the thumbnails the view got none for, once home's thumbnailers came late.
    fn land_thumbnailers(&mut self, ctx: &Ctx) {
        if self.thumbs.take_thumbnailers_landed() {
            self.request_thumbs(ctx);
        }
    }

    /// The main window draws at `scale`, `ctx.icons`' scale: the chrome and the entries wear
    /// their icons at that scale (List and Details' at the text's size), icon files once a thread
    /// decodes them, and thumbnails made at another one are asked for again. A new icon theme
    /// fetches the chrome again and re-lists. A new text size rebuilds the task pane and fetches
    /// the toolbar's and the Folders tree's icons at their size. A switch to or from a look whose
    /// frame runs under the client builds the Folders tree or the navigation pane in its place,
    /// and a switch of layout or text size draws the details and preview panes afresh.
    pub fn follow_scale(&mut self, scale: i32, ctx: &mut Ctx) {
        let nav = reprisekit::look::client_glass(&ctx.theme, true).is_some();
        if (self.tree.style == treeview::Style::Nav) != nav {
            self.build_tree(ctx);
            let place = self.place.clone();
            self.tree_follow(&place, ctx);
        }
        let sizes = shellview::listing_px(self.sv.mode, ctx.theme.text);
        self.list_icons.follow(
            scale,
            sizes,
            &mut ctx.icons,
            &mut self.sv.entries,
            &ctx.wake,
        );
        self.draw_list_icons(ctx);
        let theme = std::sync::Arc::downgrade(&ctx.icons.theme());
        let rethemed = (self.drawn_theme.replace(theme.clone())).is_some_and(|t| !t.ptr_eq(&theme));
        let bar_px = toolbar::big_icon(ctx.theme.text);
        let regrown = std::mem::replace(&mut self.toolbar_px, bar_px) != bar_px;
        if std::mem::replace(&mut self.drawn_scale, scale) != scale || rethemed || regrown {
            self.rescale_chrome(ctx);
            self.request_thumbs(ctx);
        }
        if rethemed {
            // Which icon name an entry wears depends on what the theme has.
            let _ = self.refresh(ctx);
        }
        let tree_px = treeview::icon_px(ctx.theme.text);
        if std::mem::replace(&mut self.tree_places.px, tree_px) != tree_px {
            let world = self.tree_world();
            foldertree::refetch_icons(
                &mut self.tree,
                &mut self.tree_places,
                &mut ctx.icons,
                &world.inputs(),
                (world.px, world.scale),
                &world.specials,
            );
            self.refill_tree_art(ctx);
        }
        let pane_px = taskpane::icon_px(ctx.theme.text);
        if let Some((.., px)) = &self.pane_key
            && *px != pane_px
        {
            self.build_taskpane(ctx);
        }
        self.follow_look(ctx);
        let panes = (self.shell_on, ctx.theme.text);
        if self
            .panes_drawn
            .replace(panes)
            .is_some_and(|was| was != panes)
        {
            if let Some(p) = self.pane.as_mut() {
                p.follow_text(ctx);
            }
            self.draw_list_icons(ctx);
            self.sync_details(ctx);
            self.sync_pane(ctx);
        }
    }

    /// The view drawn in mode `m`, its icons and thumbnails asked for at that mode's sizes. Only
    /// Thumbnails draws thumbnails: another mode keeps only the one the details pane shows.
    pub(crate) fn show_mode(&mut self, m: Mode, ctx: &mut Ctx) {
        self.sv.set_mode(m);
        if !m.frames() {
            // Thumbnails leaves `selected_thumb` alone: point it at the selection first.
            self.sync_details(ctx);
            for (it, e) in self.items.iter().zip(&mut self.sv.entries) {
                if self.selected_thumb.as_ref() != Some(&it.path) {
                    e.thumb = None;
                }
            }
        }
        self.draw_list_icons(ctx);
        self.request_thumbs(ctx);
        self.read_song_cells(ctx);
    }

    /// Icon files decoded for the entries landed: the details pane wears the selection's anew.
    fn land_list_icons(&mut self, ctx: &mut Ctx) -> bool {
        let landed = self.list_icons.take(&mut self.sv.entries, &mut ctx.icons);
        if landed {
            self.sync_details(ctx);
        }
        landed
    }

    /// The entries wear their theme icons at every size the view and the details pane now draw.
    pub(crate) fn draw_list_icons(&mut self, ctx: &mut Ctx) {
        let drawn = self.drawn_sizes();
        (self.list_icons).draw(drawn, &mut ctx.icons, &mut self.sv.entries);
    }

    /// The [`shellview::drawn_sizes`] of the view, and the 48 px the details pane draws the
    /// selection at under the shell layout.
    pub(crate) fn drawn_sizes(&self) -> [bool; 4] {
        let mut drawn = shellview::drawn_sizes(self.sv.mode);
        drawn[2] |= self.shell_on;
        drawn
    }

    /// Icon files a drag's image missed at its scale arrived: the host asks for the image again.
    fn take_drag_art(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let landed = self.list_icons.take_misses(&mut ctx.icons);
        (landed && self.drag.as_ref().is_some_and(|d| d.started)).then(|| Reply {
            redraw_drag: true,
            ..Reply::none()
        })
    }

    /// Theme icons decoded off the loop landed in `ctx.icons`: the list, the details pane, the
    /// Folders pane, the chrome, the menu, the dialog, the sheet's picks and the preview swap their
    /// stand-ins. Gives
    /// whether the window and the other windows changed, and whether a listed name decodes at no
    /// size, for a listing read again to pick the next.
    fn land_icons(&mut self, ctx: &mut Ctx) -> (bool, bool, bool) {
        let (listed, broken) = self.list_icons.landed(&mut ctx.icons, &mut self.sv.entries);
        if listed {
            self.sync_details(ctx);
        }
        let tree = foldertree::land_icons(&mut self.tree, &mut self.tree_places, &mut ctx.icons);
        let chrome = self.chrome_waits.landed(&mut ctx.icons);
        if chrome {
            self.rewear_chrome(ctx);
        }
        let menu = match self.popup.take() {
            Some(mut p) => {
                let px = crate::fileops::menu_icon_px(&ctx.theme);
                let landed = p.land_icons(&mut ctx.icons, px, |cmd| self.row_icons(cmd));
                self.popup = Some(p);
                landed
            }
            None => false,
        };
        let dialog = self.dialogs.up_mut().is_some_and(|d| d.land_icons(ctx)) | self.land_look();
        let error = (self.error_icon.as_mut()).is_some_and(|s| s.land(&mut ctx.icons))
            | (self.warning_icon.as_mut()).is_some_and(|s| s.land(&mut ctx.icons));
        let others = dialog | error | self.land_sheet_icons(ctx) | self.land_preview_icon(ctx);
        (listed || tree || chrome || menu, others, broken)
    }

    /// `Event::Wake`: the programs' scan, a put, job, tip walk, late listing or search, drive scan, clash check or Folders node read finished, thumbnails arrived, a
    /// connection to a server moved on, the watch, UDisks2 or gvfs saw a change or a compressed folder's times landed (which re-lists), the folder
    /// left (which follows it), or icons landed. A closing window quits here once its work is done.
    pub fn wake(&mut self, ctx: &mut Ctx) -> Reply {
        self.app_index.land();
        self.land_thumbnailers(ctx);
        let put = self.poll_put(ctx);
        let removed = self.poll_removal(ctx);
        let extracted = self.poll_extract(ctx);
        self.release_put_holds();
        if self
            .mounts_moved
            .swap(false, std::sync::atomic::Ordering::AcqRel)
        {
            // Letting go of copies whose drive went erases them.
            drop(self.clip_scratch.0.take_if(|copies| copies.drive_went()));
        }
        self.show_progress_dialogs();
        let job = self.poll_jobs(ctx);
        let shared = self.poll_shares(ctx);
        let connected = self.poll_connection(ctx);
        let acted = self.take_acting(ctx);
        self.land_sheet_defaults(ctx);
        let typed = self.land_type_reads(ctx);
        let sent = self.take_send_reads(ctx);
        let node_menu = self.take_node_menu_reads(ctx);
        let opened = self.take_opened(ctx);
        let tipped = self.poll_tip_walk(ctx);
        let clashed = self.take_clashes(ctx);
        let (landed, picked, broken) = self.land_icons(ctx);
        let browse_reply = self.take_browse(ctx);
        let browsed = browse_reply.is_some() | picked;
        let drag_copied = self.poll_drag_copies(ctx);
        let closed = self.closed_out(ctx);
        if closed.quit {
            return opened.unwrap_or_default().and(Reply {
                quit: true,
                cut_moved: put.map(|r| r.cut_moved).unwrap_or_default(),
                ..Default::default()
            });
        }
        let repinned = self.pins.as_mut().is_some_and(|p| p.take_changed());
        if repinned {
            self.refill_favorites(ctx);
            self.pane_key = None;
            self.refresh_chrome(ctx);
        }
        let organize_relisted = repinned && self.favorites_changed();
        let specials = self.land_specials();
        if specials {
            self.rewear_chrome(ctx);
            self.read_song_cells(ctx);
        }
        let mut dirty = repinned
            | landed
            | specials
            | self.land_globs(ctx)
            | tipped
            | self.take_fills(ctx)
            | self.take_link_status(ctx)
            | self.take_space(std::time::Duration::ZERO)
            | self.take_folder_free(std::time::Duration::ZERO, ctx)
            | self.land_list_icons(ctx)
            | self.land_address_completion(ctx)
            | self.land_crumb_menu(ctx);
        let mut arrived: Vec<PathBuf> = Vec::new();
        let thumbnails = self.sv.mode.frames();
        let mut icon_made = false;
        self.fit_thumbs();
        let side = self.sv.mode.thumb_px();
        for done in self.thumbs.drain() {
            let folders = (self.picture_folders.get(&done.path).into_iter().flatten())
                .filter_map(|f| self.item_index.get(f))
                .filter(|_| thumbnails);
            for &i in folders {
                if let Some(e) = self.sv.entries.get_mut(i) {
                    e.thumb = Some(
                        shellview::folder_thumb(&done.thumb, done.dims, side, done.scale).into(),
                    );
                    dirty = true;
                }
            }
            let Some(&i) = self.item_index.get(&done.path) else {
                continue;
            };
            if !thumbnails && self.bare_appimage(i) {
                let made = (done.path.clone(), self.items[i].modified);
                icon_made |= self.icons_made.insert(made);
            }
            let kind = self.items[i].kind.clone();
            let shown = thumbnails || self.selected_thumb.as_ref() == Some(&done.path);
            if let Some(e) = self.sv.entries.get_mut(i) {
                // Kept in every view, so a switch to Tiles shows it without a decode.
                if !self.items[i].is_dir {
                    e.tile = Some(shellview::tile_thumb(&done.thumb, done.dims, done.scale).into());
                }
                if shown {
                    e.thumb =
                        Some(shellview::fit_thumb(done.thumb, done.dims, side, done.scale).into());
                }
                if done.sized {
                    e.detail = shellview::image_detail(done.dims, &kind);
                }
            }
            if done.sized {
                self.image_dims.insert(done.path.clone(), done.dims);
            } else {
                self.no_size.insert(done.path.clone());
            }
            arrived.push(done.path);
            dirty = true;
        }
        if !arrived.is_empty() {
            if thumbnails {
                let view = self.view_layout(self.layout(ctx).view, ctx);
                shellview::trim_thumbs(&mut self.sv, &view);
            }
            self.sync_details(ctx);
        }
        // Every answer that landed keeps its effects: a file opened late spawns its program
        // whatever else answered in the same wake. A finished put already re-listed.
        let put = [
            Some(closed),
            job,
            shared,
            connected,
            acted,
            sent,
            node_menu,
            removed,
            extracted,
            put,
            self.take_read(ctx),
            self.take_search(ctx),
            self.take_checked(ctx),
            opened,
            self.take_gone(ctx),
            self.take_followed(ctx),
            self.take_drives(ctx),
            clashed,
            self.take_asking(ctx),
            self.take_compared(ctx),
            self.take_drag_art(ctx),
            drag_copied,
            self.take_due_sheet(ctx),
            self.take_bin_tabs(ctx),
            self.take_config(ctx),
            self.take_preview(),
            self.take_pane(ctx),
            self.take_sheet_picture(ctx),
            self.take_icon_picture(ctx),
            self.take_checksums(),
            self.take_reads(ctx),
            self.take_favorites_failed(ctx),
            browse_reply,
            icon_made.then(|| self.refresh(ctx)),
            typed.then(Reply::redraw_all),
        ]
        .into_iter()
        .flatten()
        .reduce(Reply::and)
        .filter(|r| *r != Reply::none());
        // What landed above draws whichever return below is taken: a wake whose icons land with a
        // volume snapshot that changed nothing still repaints them.
        let drawn = |dirty: bool| Reply {
            redraw: dirty,
            redraw_all: organize_relisted,
            ..Default::default()
        };
        // The picker, sheet, dialog and preview are their own windows, which only a redraw of all
        // of them repaints, whichever return below is taken.
        let put = match browsed {
            true => Some(put.unwrap_or_default().and(Reply::redraw_all())),
            false => put,
        };
        // A missing start folder opens Home: its gone report waits for the check to answer.
        let checking_here = (self.checking.as_ref()).is_some_and(|c| c.place == self.place);
        let moving_here =
            (self.renames_running()).any(|(at, to)| self.place.renamed(at, to).is_some());
        if !checking_here
            && !moving_here
            && let Some(from) = self.watch.as_mut().and_then(|w| w.take_gone())
        {
            let r = self.follow_gone(&from, ctx);
            return put.unwrap_or_default().and(r).and(drawn(dirty));
        }
        let due = self.relist.take();
        let metadata = self.gvfs.take();
        let holders: BTreeSet<PathBuf> = (metadata.iter())
            .filter_map(|f| f.parent().map(Path::to_path_buf))
            .collect();
        // A subfolder made or removed outside the window under an open Folders node.
        let regrown = match self.undoing_node_renames() {
            true => Vec::new(),
            false => (self.tree_watch.as_mut()).map_or_else(Vec::new, |w| w.take_changed()),
        };
        if !regrown.is_empty() {
            // A folder moved or deleted lost its watch: the next sync sets the watch again, so
            // one put back in its place under the same expanded node is watched.
            self.tree_watched.clear();
        }
        let mut picker = false;
        for dir in holders.iter().chain(&regrown).collect::<BTreeSet<_>>() {
            let place = Place::from_path(dir);
            self.refill_tree_node(&place, ctx);
            picker |= self.refill_browse_node(&place, ctx);
        }
        let put = match picker {
            true => Some(put.unwrap_or_default().and(Reply::redraw_all())),
            false => put,
        };
        dirty |= !holders.is_empty() || !regrown.is_empty();
        let shown = self.place.path();
        let watched = self.watch.as_mut().is_some_and(|w| w.take_changed());
        let timed = self.archives.take_timed();
        let retimed = matches!(&self.place, Place::Archive(file, _) if timed.contains(file));
        let homes = self.place == Place::Computer && self.late_homes.take();
        let relisted = broken
            || retimed
            || homes
            || shown
                .as_ref()
                .is_some_and(|p| due.contains(p) || holders.contains(p));
        // A folder made or removed here gives or takes its Folders node's +; the refresh reads
        // the node again itself.
        if (watched || relisted) && !self.search.hold_change() {
            let r = self.refresh(ctx);
            return put.unwrap_or_default().and(r).and(drawn(dirty));
        }
        if watched {
            let here = self.place.clone();
            self.refill_tree_node(&here, ctx);
        }
        if let Some(r) = self.rerun_stale(ctx) {
            return put.unwrap_or_default().and(r).and(drawn(dirty));
        }
        if let Some(r) = self.poll_volumes(ctx) {
            return put.unwrap_or_default().and(r).and(drawn(dirty));
        }
        if let Some(r) = self.poll_portable(ctx) {
            return put.unwrap_or_default().and(r).and(drawn(dirty));
        }
        if let Some(r) = put {
            return r.and(drawn(dirty));
        }
        // Rewrite a tip written before the dimensions were known.
        if let Some(crate::Hover {
            on: HoverOn::Entry(i),
            ..
        }) = self.hover
        {
            let hovered = self.items.get(i).map(|it| it.path.clone());
            if self.tip.is_some() && hovered.is_some_and(|p| arrived.contains(&p)) {
                self.show_tip(ctx);
            }
        }
        drawn(dirty)
    }

    /// The folder shown, or one above it, was deleted or moved away: show the nearest folder that exists at or above
    /// `from` (its new path after a rename in place, else its old one) in its place in the history, or Computer when
    /// its whole drive or share went. Which folders still exist is asked on a listing thread; a later answer (a dead mount) lands on a wake
    /// ([`Explorer::take_gone`]), dropped if the window has moved on by then.
    pub(crate) fn follow_gone(&mut self, from: &Path, ctx: &mut Ctx) -> Reply {
        if let Some(reply) = self.leave_drive(ctx) {
            return reply;
        }
        let from = from.to_path_buf();
        let old = self.place.path();
        let read = move || {
            let nearest = from.ancestors().find(|p| p.is_dir());
            Gone {
                nearest: nearest.map(Path::to_path_buf),
                mounted: nearest.is_some_and(reprisefs::listing::is_mount_root),
                above: old
                    .iter()
                    .flat_map(|o| o.ancestors())
                    .filter(|p| p.is_dir())
                    .map(Path::to_path_buf)
                    .collect(),
            }
        };
        match self.read_job(ctx, read) {
            Ok(gone) => self.follow_gone_to(gone, ctx),
            Err(job) => {
                self.going = Some((self.place.clone(), job));
                Reply::none()
            }
        }
    }

    /// Follows a gone folder whose check ([`Explorer::follow_gone`]) answered late, unless the
    /// window has moved on since.
    pub(crate) fn take_gone(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let gone = self.going.as_ref()?.1.take()?;
        let (from, _) = self.going.take()?;
        (from == self.place).then(|| self.follow_gone_to(gone, ctx))
    }

    /// Shows Computer once the drive of the shown folder is unmounted; None while it is mounted or
    /// the window is on its way to another place.
    pub(crate) fn leave_drive(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let root = self.on_drive.as_deref()?;
        let going_on = (self.reading.as_ref()).is_some_and(|r| r.key.0 != self.place);
        if going_on || reprisefs::listing::is_mount_root(root) {
            return None;
        }
        self.on_drive = None;
        self.history.replace(Place::Computer);
        Some(self.show(Place::Computer, ctx))
    }

    fn follow_gone_to(&mut self, gone: Gone, ctx: &mut Ctx) -> Reply {
        let Some(dir) = gone.nearest else {
            return self.refresh(ctx);
        };
        let went = self.place.path().is_some_and(|shown| {
            reprisefs::places::mount_went(&shown, &dir, gone.mounted, &self.gvfs_dir)
        });
        let place = match went {
            true => Place::Computer,
            false => Place::from_path(&dir),
        };
        if place == self.place {
            return self.refresh(ctx);
        }
        // The Folders pane still holds the old names. What changed is a folder above the old path;
        // refilling top down keeps what is open below.
        for p in gone.above.iter().rev() {
            self.refill_tree_node(&Place::from_path(p), ctx);
        }
        self.history.replace(place.clone());
        self.show(place, ctx)
    }

    /// Restores the scroll position after a re-listing, clamped to the new content.
    pub fn restore_scroll(&mut self, top: usize, left: i32, ctx: &Ctx) {
        self.sv.top = top;
        self.sv.left = left;
        let frame = self.layout(ctx).view;
        let sl = self.view_layout(frame, ctx);
        // A zero-step scroll clamps `top` in the mode's unit (px or rows).
        shellview::scroll(&mut self.sv, 0, &sl);
        let max_left = (sl.content.0 - sl.body.width).max(0);
        self.sv.left = self.sv.left.min(max_left);
    }

    /// A hover is armed and waits on a tip, or on [`POINT`]'s select, so the window asks for ticks.
    /// With tips off, an entry whose name the view cuts short still gets a tip with that name.
    pub fn tip_pending(&self, ctx: &Ctx) -> bool {
        let Some(h) = self.hover.filter(|_| self.tip.is_none()) else {
            return false;
        };
        match h.on {
            HoverOn::Entry(i) => {
                self.folders.tips || self.points_at(i) || self.cut_name(i, ctx).is_some()
            }
            HoverOn::Pane(..) | HoverOn::Chrome(_) => true,
        }
    }

    /// Single-click mode selects entry `i` once the pointer rests on it, unless it alone is
    /// selected or a button is held.
    fn points_at(&self, i: usize) -> bool {
        self.folders.single_click
            && self.sv.selection.single() != Some(i)
            && self.drag.is_none()
            && self.marquee_from.is_none()
    }

    /// `Event::Tick` at `now`: in single-click mode selects the entry the pointer has rested on
    /// [`POINT`], and shows the tip once it has rested [`HOVER`], else asks for another tick. A
    /// folder's tip starts its walk then; whichever of tick and walk finishes last shows it.
    pub fn tip_tick(&mut self, now: Instant, ctx: &mut Ctx) -> Reply {
        let Some(h) = self.hover else {
            return Reply::none();
        };
        if self.tip.is_some() {
            return Reply::none();
        }
        let mut pointed = false;
        if let HoverOn::Entry(i) = h.on
            && self.points_at(i)
            && h.due(now, POINT)
        {
            self.sv.selection.set_only(Some(i));
            self.refresh_chrome(ctx);
            pointed = true;
        }
        if !h.due(now, HOVER) {
            return Reply {
                redraw: pointed,
                tick: self.tip_pending(ctx),
                ..Reply::none()
            };
        }
        if let HoverOn::Entry(i) = h.on {
            if self.folders.tips {
                self.walk_folder_tip(i, ctx);
            } else if self.cut_name(i, ctx).is_none() {
                return Reply {
                    redraw: pointed,
                    ..Reply::none()
                };
            }
        }
        self.show_tip(ctx);
        Reply {
            redraw: pointed || self.tip.is_some(),
            ..Reply::none()
        }
    }

    /// Writes and places the tip for what the pointer rests on: an entry's
    /// infotip, or a pane row's or chrome button's plain tip. A folder whose lines have not
    /// arrived gets none yet. With tips off, an entry's tip is only its cut name.
    fn show_tip(&mut self, ctx: &Ctx) {
        let Some(h) = self.hover else {
            return;
        };
        let (lines, plain) = match h.on {
            HoverOn::Entry(i) if !self.folders.tips => match self.cut_name(i, ctx) {
                Some(name) => (vec![name], false),
                None => return,
            },
            HoverOn::Entry(i) => {
                let Some(it) = self.items.get(i) else {
                    return;
                };
                let lines = if let Some(place) = Place::of_row(&it.path) {
                    match place.shell() {
                        Some(s) => vec![s.tip().to_string()],
                        None => return,
                    }
                } else if tip_reads_folder(it) {
                    match &self.folder_tip {
                        Some((path, lines)) if *path == it.path => lines.clone(),
                        _ => return,
                    }
                } else {
                    window::infotip_lines(
                        it,
                        self.image_dims.get(&it.path).copied(),
                        self.titles.get(&it.path).map(String::as_str),
                        reprisefs::locale::is_12h(),
                    )
                };
                let name = self.cut_name(i, ctx);
                let lines = name
                    .into_iter()
                    .chain(self.hit_folder(it))
                    .chain(lines)
                    .collect();
                (lines, false)
            }
            HoverOn::Pane(i, j) => match self.pane_tip(i, j) {
                Some(tip) => (vec![tip.to_string()], true),
                None => return,
            },
            HoverOn::Chrome(on) => match self.chrome_tip(on) {
                Some(tip) => (vec![tip], true),
                None => return,
            },
        };
        let size = if plain {
            reprisekit::controls::tooltip::tip_size(&ctx.text, &ctx.theme, &lines.join("\n"))
        } else {
            reprisekit::controls::infotip::size(&ctx.text, &ctx.theme, &lines)
        };
        let room = reprisekit::controls::tooltip::shadow_room(&ctx.theme, self.layout(ctx).client);
        let at = reprisekit::controls::infotip::place(h.at, size, room);
        self.tip = Some(Tip { at, lines, plain });
    }

    /// Entry `i`'s name when the view draws it cut short; its tip leads with it whole.
    fn cut_name(&self, i: usize, ctx: &Ctx) -> Option<String> {
        let sl = self.view_layout(self.layout(ctx).view, ctx);
        let px = ctx.theme.fonts.size_px;
        let e = self.sv.entries.get(i)?;
        shellview::name_cut(&self.sv, &sl, i, &ctx.text, px).then(|| e.name.clone())
    }

    fn pane_tip(&self, i: usize, j: usize) -> Option<&str> {
        self.pane_tips.get(i)?.get(j).and_then(Option::as_deref)
    }

    /// Starts reading entry `i`'s folder tip on a thread unless a walk for
    /// it is already out or done. The lines land in [`Explorer::poll_tip_walk`].
    fn walk_folder_tip(&mut self, i: usize, ctx: &Ctx) {
        let Some(it) = self.items.get(i).filter(|it| tip_reads_folder(it)) else {
            return;
        };
        if self.tip_walk.as_ref().is_some_and(|w| w.path == it.path) {
            return;
        }
        let path = it.path.clone();
        let show_hidden = self.folders.show_hidden;
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = ctx.wake.clone();
        let (dir, flag) = (path.clone(), stop.clone());
        let spawned = std::thread::Builder::new()
            .name("reprise-explorer-tip".into())
            .spawn(move || {
                if let Some(lines) = window::folder_tip_lines(&dir, show_hidden, &flag)
                    && tx.send(lines).is_ok()
                {
                    wake.wake();
                }
            });
        if let Err(e) = spawned {
            log::warn!("explorer: cannot spawn a tip thread ({e})");
            return;
        }
        self.tip_walk = Some(TipWalk {
            path,
            stop,
            rx: Some(rx),
        });
    }

    /// Takes the walk's lines if it has answered, showing them if the hover
    /// has already waited out [`HOVER`]. `true` when a tip went up.
    pub(crate) fn poll_tip_walk(&mut self, ctx: &Ctx) -> bool {
        let Some(w) = self.tip_walk.as_mut() else {
            return false;
        };
        let Some(rx) = w.rx.as_ref() else {
            return false;
        };
        let lines = match rx.try_recv() {
            Ok(lines) => lines,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                w.rx = None;
                return false;
            }
        };
        w.rx = None;
        self.folder_tip = Some((w.path.clone(), lines));
        match self.hover {
            Some(h) if self.tip.is_none() && h.due(Instant::now(), HOVER) => {
                self.show_tip(ctx);
                self.tip.is_some()
            }
            _ => false,
        }
    }

    #[cfg(test)]
    pub(crate) fn tip_walk_out(&self) -> bool {
        self.tip_walk.as_ref().is_some_and(|w| w.rx.is_some())
    }

    /// Reads a file's Title, and an image's size, date taken and camera from its first bytes, on a
    /// job. Each file is asked for once per listing; the answer rewrites a tip already up and the
    /// panes.
    pub(crate) fn read_dims(&mut self, i: usize, ctx: &Ctx) {
        let Some(it) = self.items.get(i).filter(|it| !it.is_dir) else {
            return;
        };
        if !self.dims_asked.insert(it.path.clone()) {
            return;
        }
        let picture = it.is_image()
            && (!self.image_dims.contains_key(&it.path) || self.media.unread_picture(it));
        let it = it.clone();
        self.spawn_read_job(ctx, move || {
            let read = picture.then(|| crate::mediaprobe::read_picture(&it.path));
            // A link has no Summary page, so its target's title is not its own.
            let title = match it.is_link {
                true => Ok(None),
                false => read_title(&it.path),
            };
            let path = it.path.clone();
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                // A listing since forgets what it asked.
                if !ex.dims_asked.contains(&path) {
                    return Reply::none();
                }
                let media = read.and_then(|read| ex.media.picture_read(&it, read));
                // A mount too slow to answer says nothing about the title.
                let title = title.unwrap_or_else(|_| ex.titles.get(&path).cloned());
                if media.is_none() && ex.titles.get(&path) == title.as_ref() {
                    return Reply::none();
                }
                if let Some(dims) = media.and_then(|m| m.dimensions) {
                    ex.image_dims.insert(path.clone(), dims);
                }
                match title {
                    Some(title) => ex.titles.insert(path.clone(), title),
                    None => ex.titles.remove(&path),
                };
                let hovered = match ex.hover {
                    Some(crate::Hover {
                        on: HoverOn::Entry(i),
                        ..
                    }) => ex.items.get(i).is_some_and(|it| it.path == path),
                    _ => false,
                };
                if hovered && ex.tip.is_some() {
                    ex.show_tip(ctx);
                }
                ex.build_taskpane(ctx);
                ex.sync_details(ctx);
                Reply::redraw()
            })
        });
    }

    /// What a tip hangs from at `(x, y)`: a chrome button ([`Explorer::chrome_tip_at`]), a view
    /// entry ([`shellview::name_hit`]) or a task pane row with a tip.
    fn tip_target(&self, x: i32, y: i32, lay: &window::Layout, ctx: &Ctx) -> Option<HoverOn> {
        if let Some(on) = self.chrome_tip_at(x, y, lay, ctx) {
            return Some(HoverOn::Chrome(on));
        }
        let px = ctx.theme.fonts.size_px;
        if lay.view.contains(x, y) {
            if self.sv.edit.is_some() {
                return None;
            }
            let sl = self.view_layout(lay.view, ctx);
            return shellview::name_hit(&self.sv, &sl, x, y, &ctx.text, px).map(HoverOn::Entry);
        }
        let r = lay.tasks.filter(|r| r.contains(x, y))?;
        let controls = ctx.theme.controls();
        let tl = taskpane::layout(&self.taskpane, &ctx.text, px, r, &controls);
        match taskpane::hit(&self.taskpane, &tl, x, y) {
            taskpane::Hit::Row(i, j) if self.pane_tip(i, j).is_some() => Some(HoverOn::Pane(i, j)),
            _ => None,
        }
    }

    /// Arms, re-arms or drops the tip for the pointer at `(x, y)`
    /// ([`Explorer::tip_target`]). `true` when the window needs repainting.
    /// No tip arms while a sheet, a box or another window has the keyboard, or a menu is open.
    pub fn hover_view(&mut self, x: i32, y: i32, lay: &window::Layout, ctx: &Ctx) -> bool {
        let held = !self.keyboard || self.popup.is_some();
        let Some(on) = self.tip_target(x, y, lay, ctx).filter(|_| !held) else {
            return self.hide_tip();
        };
        let up = self.tip.is_some();
        let rest = crate::Hover::moved(self.hover, Some(on), (x, y), up, Instant::now());
        if rest == self.hover {
            return false;
        }
        if self.hover.is_none_or(|h| h.on != on) {
            self.tip_walk = None;
            self.folder_tip = None;
            if let HoverOn::Entry(i) = on {
                self.read_dims(i, ctx);
            }
        }
        self.hover = rest;
        self.tip.take().is_some()
    }

    /// Drops the infotip and its arming; `true` when a tip was on screen.
    pub fn hide_tip(&mut self) -> bool {
        self.hover = None;
        self.tip_walk = None;
        self.folder_tip = None;
        self.tip.take().is_some()
    }
}

/// A folder whose tip lists its contents: not a drive, not a symlink to a folder, not a Desktop
/// row.
fn tip_reads_folder(it: &Item) -> bool {
    it.is_folder() && it.drive.is_none() && Place::of_row(&it.path).is_none()
}

/// The Title of the file at `path` as one line, or Err when its mount does not answer in time.
fn read_title(path: &Path) -> std::io::Result<Option<String>> {
    let at = path.to_path_buf();
    let title = repriseapp::thumbs::named_read(path, move || {
        reprisefs::meta::get(&at, reprisefs::meta::TITLE)
    });
    let title = match title {
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => return Err(e),
        title => title.ok().flatten(),
    };
    Ok(title.and_then(|t| reprisefs::meta::title_line(&t)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::dialogs::Dialog;
    use crate::place::Place;
    use crate::tests::test_ctx;
    use repriseapp::KeyInput;
    use repriseapp::thumbs::Done;
    use reprisekit::raster::Canvas;

    /// One image (by name; nothing decodes it), one text file and one subfolder, in Thumbnails.
    fn explorer(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("a.png"), "not really a png").expect("write");
        std::fs::write(dir.path().join("b.txt"), "text").expect("write");
        std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
        ex.sv.mode = Mode::Thumbnails;
        ex.request_thumbs(ctx);
        ex.keyboard = true;
        (dir, ex)
    }

    fn index_of(ex: &Explorer, name: &str) -> usize {
        ex.items
            .iter()
            .position(|it| it.name == name)
            .unwrap_or_else(|| panic!("{name} is not in the listing"))
    }

    fn centre(ex: &Explorer, ctx: &Ctx, i: usize) -> (i32, i32) {
        let lay = ex.layout(ctx);
        let sl = ex.view_layout(lay.view, ctx);
        let cell = sl.cells[i];
        (cell.x + cell.width / 2, cell.y + cell.height / 2)
    }

    fn hover(ex: &mut Explorer, ctx: &Ctx, i: usize) -> bool {
        let (x, y) = centre(ex, ctx, i);
        let lay = ex.layout(ctx);
        ex.hover_view(x, y, &lay, ctx)
    }

    #[test]
    fn single_click_selects_the_entry_the_pointer_rests_on_and_tips_off_show_none() {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        ex.folders.single_click = true;
        ex.folders.tips = false;
        let i = index_of(&ex, "b.txt");
        hover(&mut ex, &ctx, i);
        let since = ex.hover.expect("armed").since;
        assert!(ex.tip_pending(&ctx));
        ex.tip_tick(since + POINT - Duration::from_millis(1), &mut ctx);
        assert_eq!(ex.sv.selection.single(), None, "too soon");
        assert!(ex.tip_tick(since + POINT, &mut ctx).redraw);
        assert_eq!(ex.sv.selection.single(), Some(i));
        assert!(!ex.tip_pending(&ctx), "with tips off nothing else is due");
        ex.tip_tick(since + HOVER, &mut ctx);
        assert!(ex.tip.is_none());
    }

    #[test]
    fn only_a_file_with_an_image_mime_is_worth_decoding() {
        let mut ctx = test_ctx();
        let (_dir, ex) = explorer(&mut ctx);
        let by = |name: &str| &ex.items[index_of(&ex, name)];
        assert!(by("a.png").is_image());
        assert!(!by("b.txt").is_image());
        assert!(!by("sub").is_image());
    }

    /// A tick after `HOVER` on the hovered entry.
    fn settle(ex: &mut Explorer, ctx: &mut Ctx) -> Reply {
        let since = ex.hover.expect("a hover is armed").since;
        ex.tip_tick(since + HOVER, ctx)
    }

    #[test]
    fn a_hover_shows_the_tip_after_900_ms() {
        const EXPECTED_HOVER_MS: u64 = 900;
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        let i = index_of(&ex, "b.txt");

        hover(&mut ex, &ctx, i);
        let since = ex.hover.expect("the motion arms a hover").since;
        assert!(ex.tip.is_none(), "motion alone never shows a tip");
        assert!(ex.tip_pending(&ctx), "the window asks for ticks");

        let early = ex.tip_tick(
            since + Duration::from_millis(EXPECTED_HOVER_MS - 1),
            &mut ctx,
        );
        assert!(
            early.tick && !early.redraw,
            "too soon: wait for the next tick"
        );
        assert!(ex.tip.is_none());

        let on_time = ex.tip_tick(since + Duration::from_millis(EXPECTED_HOVER_MS), &mut ctx);
        assert!(on_time.redraw && !on_time.tick);
        let lines = ex.tip.as_ref().expect("the tick shows it").lines.clone();
        assert!(lines[0].starts_with("Type: "), "{lines:?}");

        let later = settle(&mut ex, &mut ctx);
        assert!(!later.redraw && !later.tick);
        assert_eq!(ex.tip.as_ref().expect("still up").lines, lines);
    }

    #[test]
    fn moving_off_the_entry_or_pressing_a_key_drops_the_tip() {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        let i = index_of(&ex, "b.txt");

        hover(&mut ex, &ctx, i);
        settle(&mut ex, &mut ctx);
        assert!(ex.tip.is_some());
        let lay = ex.layout(&ctx);
        let dirty = ex.hover_view(
            lay.view.x + lay.view.width / 2,
            lay.view.bottom() - 4,
            &lay,
            &ctx,
        );
        assert!(dirty, "the tip that went has to be painted out");
        assert!(ex.tip.is_none() && ex.hover.is_none());

        hover(&mut ex, &ctx, i);
        settle(&mut ex, &mut ctx);
        assert!(ex.tip.is_some());
        let reply = ex.key(
            KeyInput {
                sym: reprisekit::textedit::keysym::TAB,
                utf8: None,
                mods: repriseapp::Mods::default(),
                edit: None,
            },
            &mut ctx,
        );
        assert!(reply.redraw);
        assert!(ex.tip.is_none() && ex.hover.is_none());
    }

    #[test]
    fn a_window_without_the_keyboard_drops_its_tip_and_arms_none() {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        let i = index_of(&ex, "b.txt");
        hover(&mut ex, &ctx, i);
        settle(&mut ex, &mut ctx);
        assert!(ex.tip.is_some());

        let reply = ex.event(crate::MAIN, Event::Focus(false), &mut ctx);
        assert!(reply.redraw, "the tip that went has to be painted out");
        assert!(ex.tip.is_none() && ex.hover.is_none());
        hover(&mut ex, &ctx, i);
        assert!(
            ex.hover.is_none() && !ex.tip_pending(&ctx),
            "no hover arms while a sheet has the keys"
        );

        ex.event(crate::MAIN, Event::Focus(true), &mut ctx);
        hover(&mut ex, &ctx, i);
        settle(&mut ex, &mut ctx);
        assert!(
            ex.tip.is_some(),
            "the keyboard back, the rest shows the tip"
        );
    }

    #[test]
    fn a_folder_tip_lists_the_folder_once_its_job_answers() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        std::fs::write(dir.path().join("sub").join("inner.txt"), "1234").expect("write");
        let i = index_of(&ex, "sub");

        hover(&mut ex, &ctx, i);
        let since = ex.hover.expect("armed").since;
        let reply = ex.tip_tick(since + HOVER, &mut ctx);
        assert!(!reply.redraw && ex.tip.is_none());

        let waited = Instant::now()
            .checked_sub(HOVER)
            .expect("a clock past HOVER");
        ex.hover.as_mut().expect("armed").since = waited;
        ex.finish_puts(&mut ctx);
        let lines = &ex.tip.as_ref().expect("the answer shows it").lines;
        assert_eq!(lines, &["Size: 4 bytes", "Files: inner.txt"]);
    }

    /// Past the name in Details (the Size column) arms nothing.
    #[test]
    fn the_tip_shows_in_icons_list_and_details() {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        let i = index_of(&ex, "b.txt");
        for mode in [Mode::Icons, Mode::List, Mode::Details] {
            ex.sv.set_mode(mode);
            ex.hide_tip();
            let lay = ex.layout(&ctx);
            let sl = ex.view_layout(lay.view, &ctx);
            let px = ctx.theme.fonts.size_px;
            let name = shellview::label_rect(&ex.sv, &sl, i, &ctx.text, px);
            let (x, y) = (name.x + 2, name.y + name.height / 2);
            ex.hover_view(x, y, &lay, &ctx);
            settle(&mut ex, &mut ctx);
            let lines = &ex.tip.as_ref().unwrap_or_else(|| panic!("{mode:?}")).lines;
            assert!(lines[0].starts_with("Type: "), "{mode:?}: {lines:?}");
            if mode == Mode::Details {
                ex.hover_view(name.right() + 80, y, &lay, &ctx);
                assert!(ex.tip.is_none() && ex.hover.is_none(), "the Size column");
            }
        }
    }

    const LONG: &str =
        "a rather long file name for wrapping tests at large text and a few words more.txt";

    /// An explorer on a folder holding [`LONG`] next to the usual files.
    fn with_long_name(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
        let (dir, _) = explorer(ctx);
        std::fs::write(dir.path().join(LONG), "text").expect("write");
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
        ex.keyboard = true;
        (dir, ex)
    }

    /// The tip's lines once the pointer has rested on `name`'s label, if one shows.
    fn tip_on_label(ex: &mut Explorer, ctx: &mut Ctx, name: &str) -> Option<Vec<String>> {
        ex.hide_tip();
        let lay = ex.layout(ctx);
        let sl = ex.view_layout(lay.view, ctx);
        let px = ctx.theme.fonts.size_px;
        let r = shellview::label_rect(&ex.sv, &sl, index_of(ex, name), &ctx.text, px);
        ex.hover_view(r.x + 2, r.y + r.height / 2, &lay, ctx);
        settle(ex, ctx);
        ex.tip.as_ref().map(|t| t.lines.clone())
    }

    #[test]
    fn a_name_the_view_cuts_short_leads_its_tip_whole() {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = with_long_name(&mut ctx);
        for pct in [100, 150] {
            ctx.theme = reprisekit::theme::Theme::default().with_text_size(pct);
            for mode in [
                Mode::Icons,
                Mode::List,
                Mode::Details,
                Mode::Tiles,
                Mode::Thumbnails,
            ] {
                ex.sv.set_mode(mode);
                for (name, whole) in [(LONG, true), ("b.txt", false)] {
                    let lines = tip_on_label(&mut ex, &mut ctx, name)
                        .unwrap_or_else(|| panic!("{mode:?} at {pct}%"));
                    assert_eq!(lines[0] == name, whole, "{mode:?} at {pct}%: {lines:?}");
                    assert!(
                        lines[whole as usize].starts_with("Type: "),
                        "{mode:?} at {pct}%: {lines:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn with_tips_off_a_cut_name_still_shows_whole_and_alone() {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = with_long_name(&mut ctx);
        ex.folders.tips = false;
        ex.sv.set_mode(Mode::List);
        assert_eq!(
            tip_on_label(&mut ex, &mut ctx, LONG),
            Some(vec![LONG.to_string()])
        );
        assert_eq!(tip_on_label(&mut ex, &mut ctx, "b.txt"), None);
    }

    /// The plain tip a rest at `r`'s centre shows, its lines joined; `None` when none comes up.
    fn chrome_tip_on(
        ex: &mut Explorer,
        ctx: &mut Ctx,
        r: reprisekit::raster::Rect,
    ) -> Option<String> {
        ex.hide_tip();
        let lay = ex.layout(ctx);
        ex.hover_view(r.x + r.width / 2, r.y + r.height / 2, &lay, ctx);
        ex.hover?;
        settle(ex, ctx);
        let tip = ex.tip.as_ref()?;
        assert!(tip.plain, "a plain tooltip, not an infotip");
        Some(tip.lines.join("\n"))
    }

    /// The nav row's and command bar's picture-only buttons name themselves in a tip, Back the
    /// folder it returns to.
    #[test]
    fn the_shell_layout_s_picture_buttons_show_their_tips() {
        use reprisekit::interface::Interface;
        let dir = tempfile::tempdir().expect("a temp dir");
        let sub = dir.path().join("Reports");
        std::fs::create_dir(&sub).expect("mkdir");
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(Interface::Glass);
        let here = Place::Folder(dir.path().to_path_buf());
        let mut ex = crate::tests::test_explorer(here.clone(), &mut ctx);
        ex.keyboard = true;
        ex.run(crate::commands::Command::GoTo(Place::Folder(sub)), &mut ctx);
        let sl = ex.shell_layout(&ctx).expect("Glass takes the shell layout");
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        let crumbs = ex.navrow.crumbs_layout(&sl.navrow(), &ctx.text, px, &cm);
        let bar = ex.cmdbar_layout(sl.command, &ctx);
        let (views, views_drop) = bar.views.expect("the Views button");
        let back = format!("Back to {}", ex.title_of(&here));
        for (r, want) in [
            (sl.buttons.back, back.as_str()),
            (sl.buttons.forward, "Forward"),
            (crumbs.refresh, "Refresh"),
            (views, "Views"),
            (views_drop, "Views options"),
            (bar.pane.expect("the Preview pane button"), "Preview pane"),
        ] {
            assert_eq!(chrome_tip_on(&mut ex, &mut ctx, r).as_deref(), Some(want));
        }
        let organize = bar.items[0].main;
        assert_eq!(
            chrome_tip_on(&mut ex, &mut ctx, organize),
            None,
            "a labelled command"
        );
    }

    /// The Standard Buttons toolbar's buttons name themselves in a tip, the picture-only and
    /// greyed ones included.
    #[test]
    fn the_standard_buttons_show_their_tips() {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        let r = ex.layout(&ctx).toolbar.expect("the toolbar");
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        let rects = toolbar::layout(&ex.toolbar, &ctx.text, px, r, &cm);
        for (i, want) in [(0, "Back"), (1, "Forward"), (2, "Up"), (6, "Views")] {
            assert_eq!(
                chrome_tip_on(&mut ex, &mut ctx, rects[i]).as_deref(),
                Some(want)
            );
        }
    }

    #[test]
    fn a_place_link_in_the_pane_shows_its_tip() {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        ex.settings.folders = false;
        ex.build_taskpane(&mut ctx);
        let lay = ex.layout(&ctx);
        let r = lay.tasks.expect("the task pane");
        let px = ctx.theme.fonts.size_px;
        let controls = ctx.theme.controls();
        let tl = taskpane::layout(&ex.taskpane, &ctx.text, px, r, &controls);
        let goto = crate::commands::Command::GoTo(Place::Computer);
        let (i, j) = (0..ex.pane_cmds.len())
            .find_map(|i| Some((i, ex.pane_cmds[i].iter().position(|c| *c == goto)?)))
            .expect("a Computer link");
        let row = tl.rows[i][j];
        ex.hover_view(row.x + 4, row.y + row.height / 2, &lay, &ctx);
        settle(&mut ex, &mut ctx);
        let tip = ex.tip.as_ref().expect("the link's tip");
        assert!(tip.plain, "a plain tooltip, not an infotip");
        assert_eq!(tip.lines, [reprisefs::places::ShellPlace::Computer.tip()]);

        let task = tl.rows[0][0];
        ex.hover_view(task.x + 4, task.y + task.height / 2, &lay, &ctx);
        assert!(ex.hover.is_none() && ex.tip.is_none(), "a task has no tip");
    }

    /// One walk at a time, only after the rest; a walk still out never holds the window open on close.
    #[test]
    fn a_folder_tip_walk_waits_for_the_rest_and_stops_when_left() {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        let (sub, txt) = (index_of(&ex, "sub"), index_of(&ex, "b.txt"));

        hover(&mut ex, &ctx, sub);
        assert!(!ex.busy(), "motion alone walks nothing");
        let since = ex.hover.expect("armed").since;
        ex.tip_tick(since + HOVER - Duration::from_millis(1), &mut ctx);
        assert!(ex.tip_walk.is_none(), "too soon to walk");
        settle(&mut ex, &mut ctx);
        let walk = ex.tip_walk.as_ref().expect("the rest starts the walk");
        let stop = walk.stop.clone();
        assert!(!ex.busy(), "a tip walk is no work to wait for");

        hover(&mut ex, &ctx, txt);
        assert!(
            stop.load(Ordering::Relaxed),
            "leaving the folder stops its walk"
        );
        assert!(ex.tip_walk.is_none());

        hover(&mut ex, &ctx, sub);
        settle(&mut ex, &mut ctx);
        let stop = ex.tip_walk.as_ref().expect("walking again").stop.clone();
        ex.hide_tip();
        assert!(stop.load(Ordering::Relaxed), "a dropped tip stops its walk");

        hover(&mut ex, &ctx, sub);
        settle(&mut ex, &mut ctx);
        assert!(ex.tip_walk.is_some());
        let reply = ex.run(crate::commands::Command::Close, &mut ctx);
        assert!(reply.quit, "close quits with a tip walk out");
    }

    #[test]
    fn a_folder_tip_for_an_entry_left_behind_is_dropped() {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        let (sub, txt) = (index_of(&ex, "sub"), index_of(&ex, "b.txt"));
        hover(&mut ex, &ctx, sub);
        hover(&mut ex, &ctx, txt);
        ex.finish_puts(&mut ctx);
        assert!(ex.folder_tip.is_none());
        assert!(ex.tip.is_none(), "b.txt's own tip waits for its tick");
    }

    #[test]
    fn another_entry_re_arms_the_tip() {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        let (a, b) = (index_of(&ex, "a.png"), index_of(&ex, "b.txt"));

        hover(&mut ex, &ctx, a);
        settle(&mut ex, &mut ctx);
        assert!(ex.tip.is_some());

        assert!(hover(&mut ex, &ctx, b), "the old tip has to be rubbed out");
        assert!(ex.tip.is_none());
        assert!(ex.hover.is_some_and(|h| h.on == HoverOn::Entry(b)) && ex.tip_pending(&ctx));
    }

    #[test]
    fn a_thumbnail_arriving_rewrites_the_tip_under_the_pointer() {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        let i = index_of(&ex, "a.png");
        let path = ex.items[i].path.clone();

        hover(&mut ex, &ctx, i);
        settle(&mut ex, &mut ctx);
        let before = ex.tip.as_ref().expect("a tip").lines.clone();
        assert!(before[0].starts_with("Type: "), "{before:?}");

        ex.thumbs.deliver(Done {
            sized: true,
            path,
            thumb: Canvas::new(4, 3),
            dims: (800, 600),
            generation: ex.generation,
            scale: 1,
        });
        let reply = ex.wake(&mut ctx);

        assert!(reply.redraw);
        let after = ex.tip.as_ref().expect("still a tip").lines.clone();
        assert_eq!(after[0], "Dimensions: 800 x 600");
        assert_eq!(ex.sv.entries[i].detail[0], "800 x 600");
        assert!(ex.sv.entries[i].thumb.is_some());
    }

    /// Outside Thumbnails and Tiles the size comes from the file header.
    #[test]
    fn list_view_reads_an_images_size_from_its_header() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(800u32.to_be_bytes());
        png.extend(600u32.to_be_bytes());
        std::fs::write(dir.path().join("a.png"), png).expect("write");
        ex.sv.set_mode(Mode::List);
        let i = index_of(&ex, "a.png");

        let lay = ex.layout(&ctx);
        let sl = ex.view_layout(lay.view, &ctx);
        let px = ctx.theme.fonts.size_px;
        let name = shellview::label_rect(&ex.sv, &sl, i, &ctx.text, px);
        ex.hover_view(name.x + 2, name.y + name.height / 2, &lay, &ctx);
        ex.finish_puts(&mut ctx);
        settle(&mut ex, &mut ctx);
        let lines = &ex.tip.as_ref().expect("a tip").lines;
        assert_eq!(lines[0], "Dimensions: 800 x 600");
        assert!(ex.sv.entries[i].thumb.is_none(), "List decodes nothing");

        ex.hide_tip();
        ex.image_dims.clear();
        ex.dims_asked.clear();
        ex.sv.selection.clear();
        ex.sv.selection.set.insert(i);
        ex.build_taskpane(&mut ctx);
        ex.finish_puts(&mut ctx);
        let details = match &ex.taskpane.sections.last().expect("Details").body {
            taskpane::Body::Lines(lines) => lines.clone(),
            taskpane::Body::Links(_) => panic!("Details holds lines"),
        };
        assert!(
            details.contains(&("Dimensions: 800 x 600".to_string(), false)),
            "{details:?}"
        );
    }

    /// Waits up to five seconds for every [`Explorer::spawn_read_job`] read to answer.
    fn reads_answer(ex: &mut Explorer, ctx: &mut Ctx) -> bool {
        let until = Instant::now() + std::time::Duration::from_secs(5);
        while !ex.reads.is_empty() && Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
            ex.take_reads(ctx);
        }
        ex.reads.is_empty()
    }

    #[test]
    fn a_title_typed_on_the_summary_page_shows_in_the_panes_and_the_tip() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let path = dir.path().join("a.png");
        let key = reprisefs::meta::TITLE;
        if reprisefs::meta::set(&path, key, Some("Lake\nat dawn")).is_err() {
            eprintln!("no user attributes on the temp dir: skipping");
            return;
        }
        let shown = |ex: &Explorer| {
            let it = &ex.items[index_of(ex, "a.png")];
            ex.shown_media(it).and_then(|m| m.title)
        };
        ex.sv.selection.set_only(Some(index_of(&ex, "a.png")));
        ex.build_taskpane(&mut ctx);
        assert!(reads_answer(&mut ex, &mut ctx), "the read answers");
        let title = shown(&ex).expect("a title");
        assert!(
            title.starts_with("Lake") && !title.contains('\n'),
            "{title:?}"
        );
        let details = format!("{:?}", ex.taskpane.sections.last());
        assert!(details.contains(&format!("Title: {title}")), "{details}");
        let it = &ex.items[index_of(&ex, "a.png")];
        let tip = window::infotip_lines(it, None, Some(&title), true);
        assert_eq!(tip[0], format!("Title: {title}"));
        let long = window::infotip_lines(it, None, Some(&"word ".repeat(40)), true);
        assert!(
            long[0].ends_with("word...") && long[0].len() < 90,
            "{long:?}"
        );

        reprisefs::meta::set(&path, key, None).expect("cleared");
        ex.refresh(&mut ctx);
        ex.sv.selection.set_only(Some(index_of(&ex, "a.png")));
        ex.build_taskpane(&mut ctx);
        assert!(reads_answer(&mut ex, &mut ctx), "the read answers");
        assert_eq!(shown(&ex), None, "a title taken away goes");
    }

    #[test]
    fn a_fifo_named_like_an_image_neither_hangs_its_size_read_nor_holds_a_close() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let fifo = dir.path().join("x.png");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.is_ok_and(|s| s.success()), "mkfifo x.png");
        ex.refresh(&mut ctx);
        ex.sv.set_mode(Mode::List);
        let i = index_of(&ex, "x.png");

        ex.read_dims(i, &ctx);
        assert!(!ex.busy(), "a size read is not work a close waits for");
        let reply = ex.close(&mut ctx);
        assert!(reply.quit, "the window quits at once");
        assert!(reads_answer(&mut ex, &mut ctx), "the read answers");
        assert!(!ex.image_dims.contains_key(&fifo), "a FIFO has no size");
    }

    #[test]
    fn closing_the_sheet_stops_its_folder_walk() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let sub = dir.path().join("sub");
        for n in 0..50 {
            std::fs::write(sub.join(format!("{n}.txt")), "x").expect("write");
        }
        let i = index_of(&ex, "sub");
        ex.sv.selection.clear();
        ex.sv.selection.set.insert(i);
        ex.sv.selection.focus = Some(i);
        ex.properties(&mut ctx);
        ex.finish_puts(&mut ctx);
        let p = ex.props.as_ref().expect("the sheet is up");
        let stop = p.walk.flag();
        assert!(!stop.load(std::sync::atomic::Ordering::Relaxed));

        ex.props = None;
        assert!(
            stop.load(std::sync::atomic::Ordering::Relaxed),
            "the walk's stop flag is set"
        );
    }

    #[test]
    fn a_thumbnail_arriving_after_a_sort_lands_on_its_entry() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let before = index_of(&ex, "a.png");
        // By Size: b.txt (4 bytes) moves ahead of a.png (16).
        ex.sv.sort = Some((1, true));
        ex.resort();
        let a = index_of(&ex, "a.png");
        assert_ne!(a, before, "the sort moved a.png");

        ex.thumbs.deliver(Done {
            sized: true,
            path: dir.path().join("a.png"),
            thumb: Canvas::new(4, 3),
            dims: (800, 600),
            generation: ex.generation,
            scale: 1,
        });
        ex.wake(&mut ctx);

        assert!(ex.sv.entries[a].thumb.is_some(), "a.png has its thumbnail");
        assert_eq!(ex.sv.entries[a].name, "a.png");
        let others = (0..ex.sv.entries.len()).filter(|&i| i != a);
        assert!(others.into_iter().all(|i| ex.sv.entries[i].thumb.is_none()));
    }

    #[test]
    fn a_folders_picture_is_its_thumbnail_and_stays_through_a_relisting() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let trip = dir.path().join("trip");
        std::fs::create_dir(&trip).expect("mkdir");
        std::fs::create_dir(dir.path().join("plain")).expect("mkdir");
        let picture = trip.join("cover.png");
        reprisefs::meta::set_folder_look(
            &trip,
            reprisefs::meta::FolderLook {
                picture: Some(Some(&picture)),
                ..Default::default()
            },
        )
        .expect("a picture");
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.mode = Mode::Thumbnails;
        ex.request_thumbs(&ctx);
        assert!(ex.thumbs.asked(&picture, 1), "the picture is asked for");
        assert!(!ex.thumbs.asked(&trip, 1), "the folder itself is not");

        ex.thumbs.deliver(Done {
            sized: true,
            path: picture.clone(),
            thumb: Canvas::new(4, 3),
            dims: (800, 600),
            generation: ex.generation,
            scale: 1,
        });
        assert!(ex.wake(&mut ctx).redraw);
        let trip_at = index_of(&ex, "trip");
        let e = &ex.sv.entries[trip_at];
        assert!(e.thumb.is_some(), "the folder wears its picture");
        assert!(e.detail.is_empty(), "a folder shows no picture size");
        assert!(ex.sv.entries[index_of(&ex, "plain")].thumb.is_none());

        let _ = ex.refresh(&mut ctx);
        ex.finish_puts(&mut ctx);
        let trip_at = index_of(&ex, "trip");
        assert!(
            ex.sv.entries[trip_at].thumb.is_some(),
            "kept, not asked again"
        );
    }

    #[test]
    fn large_thumbnails_ask_for_larger_pictures_and_icons_and_the_choice_is_kept() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let path = dir.path().join("a.png");
        let run = |ex: &mut Explorer, ctx: &mut Ctx, mode: Mode| {
            ex.run(crate::commands::Command::Mode(mode), ctx);
            ex.follow_scale(1, ctx);
            assert!(ex.thumbs.asked(&path, 1), "{mode:?} asks for its own size");
            ex.thumbs.deliver(Done {
                sized: true,
                path: path.clone(),
                thumb: Canvas::new(400, 300),
                dims: (800, 600),
                generation: ex.generation,
                scale: 1,
            });
            ex.wake(ctx);
            let at = |n| &ex.sv.entries[index_of(ex, n)];
            let thumb = at("a.png").thumb.as_ref().expect("a thumbnail");
            let icon = at("b.txt").thumb_icon.as_ref().map(|c| c.height);
            (thumb.device_size(), icon)
        };
        for (mode, want, icon, name) in [
            (Mode::LargeThumbnails, (190, 143), 190, "large-thumbnails"),
            (Mode::Thumbnails, (94, 71), 94, "thumbnails"),
        ] {
            assert_eq!(run(&mut ex, &mut ctx, mode), (want, Some(icon)));
            assert_eq!(ex.settings.view.as_deref(), Some(name));
        }
    }

    #[test]
    fn a_new_draw_scale_asks_again_and_keeps_the_old_thumbnail_until_then() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let path = dir.path().join("a.png");
        let deliver = |ex: &mut Explorer, ctx: &mut Ctx, scale: i32| {
            ex.thumbs.deliver(Done {
                sized: true,
                path: path.clone(),
                thumb: Canvas::new(400, 300),
                dims: (800, 600),
                generation: ex.generation,
                scale,
            });
            ex.wake(ctx);
        };
        deliver(&mut ex, &mut ctx, 1);
        ex.follow_scale(1, &mut ctx);
        assert!(!ex.thumbs.asked(&path, 2));
        let a = index_of(&ex, "a.png");

        ctx.icons.set_scale(2);
        ex.follow_scale(2, &mut ctx);
        assert!(ex.thumbs.asked(&path, 2), "asked for at scale 2");
        let kept = ex.sv.entries[a].thumb.as_ref().expect("the old one shows");
        assert_eq!((kept.scale(), kept.device_size()), (1, (94, 71)));

        deliver(&mut ex, &mut ctx, 2);
        let t = ex.sv.entries[a].thumb.as_ref().expect("the new one");
        assert_eq!((t.scale(), t.device_size()), (2, (188, 142)));
        assert!(!ex.thumbs.asked(&path, 2));
    }

    /// Tiles fetch a theme icon at 48 px only; each view switch wears the icons at the new size
    /// before the next frame, with nothing to wait for.
    #[test]
    fn a_view_switch_wears_the_icons_at_the_new_size_at_once() {
        let root = tempfile::tempdir().expect("a temp dir");
        let mut ctx = test_ctx();
        ctx.icons = chrome_theme(root.path());
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let i = index_of(&ex, "sub");
        let widths = |ex: &Explorer| {
            let e = &ex.sv.entries[i];
            [&e.icon, &e.icon32, &e.icon48, &e.thumb_icon].map(|c| c.as_ref().map(|c| c.width))
        };
        assert_eq!(ex.sv.mode, Mode::Tiles);
        assert_eq!(widths(&ex), [None, None, Some(48), None]);

        for (mode, px) in [
            (Mode::Icons, 32),
            (Mode::List, 16),
            (Mode::Details, 16),
            (Mode::Thumbnails, 94),
            (Mode::Tiles, 48),
        ] {
            ex.run(crate::commands::Command::Mode(mode), &mut ctx);
            let e = &ex.sv.entries[i];
            let drawn = match mode {
                Mode::List | Mode::Details => shellview::list_icon(e, 16, 1),
                Mode::Icons => e.icon32.as_ref(),
                Mode::Thumbnails | Mode::LargeThumbnails => e.thumb_icon.as_ref(),
                Mode::Tiles => e.icon48.as_ref(),
            };
            assert_eq!(drawn.map(|c| c.width), Some(px), "{mode:?}");
        }
        assert_eq!(widths(&ex), [Some(16), Some(32), Some(48), Some(94)]);
    }

    #[test]
    fn a_folder_in_thumbnails_fills_most_of_its_frame_at_scale_1_and_2() {
        const INK: u32 = 0xff20_8040;
        let root = tempfile::tempdir().expect("a temp dir");
        let mut ctx = test_ctx();
        ctx.icons = chrome_theme(root.path());
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.run(crate::commands::Command::Mode(Mode::Thumbnails), &mut ctx);
        for s in [1, 2] {
            ctx.icons.set_scale(s);
            ex.follow_scale(s, &mut ctx);
            let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
            let cell = sl.cells[index_of(&ex, "sub")];
            let mut c = Canvas::with_scale(792, 573, s);
            ctx.at_scale(s, |ctx| crate::window::draw(&ex, &mut c, ctx));
            let (dw, y) = (
                c.device_size().0 as i32,
                (cell.y + shellview::THUMB_FRAME / 2) * s,
            );
            let inked = ((cell.x * s)..(cell.right() * s))
                .filter(|&x| c.pixels[(y * dw + x) as usize] == INK)
                .count() as i32;
            assert!(
                inked * 4 >= shellview::THUMB_FRAME * s * 3,
                "the folder spans at least 3/4 of the {} px frame at scale {s}, got {inked}",
                shellview::THUMB_FRAME * s
            );
        }
    }

    fn glass_ctx() -> Ctx {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
        ctx
    }

    #[test]
    fn the_details_pane_draws_the_selection_at_48_px_in_details_view() {
        let root = tempfile::tempdir().expect("a temp dir");
        let mut ctx = glass_ctx();
        ctx.icons = chrome_theme(root.path());
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.follow_scale(1, &mut ctx);
        ex.run(crate::commands::Command::Mode(Mode::Details), &mut ctx);
        ex.sv.selection.set = [index_of(&ex, "sub")].into();
        ex.refresh_chrome(&mut ctx);
        let icon = ex.details.facts.icon.as_ref().expect("an icon");
        assert_eq!((icon.width, icon.height), (48, 48));
    }

    #[test]
    fn the_details_pane_draws_a_picked_pictures_thumbnail() {
        let mut ctx = glass_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        ex.follow_scale(1, &mut ctx);
        ex.run(crate::commands::Command::Mode(Mode::Details), &mut ctx);
        let i = index_of(&ex, "a.png");
        let path = ex.items[i].path.clone();
        ex.thumbs.cancel_all(ex.generation);
        ex.sv.selection.set = [i].into();
        ex.refresh_chrome(&mut ctx);
        assert!(ex.thumbs.asked(&path, 1), "asked for in Details view");
        let mut thumb = Canvas::new(94, 71);
        thumb.pixels.fill(0xff20_8040);
        ex.thumbs.deliver(Done {
            sized: true,
            path,
            thumb,
            dims: (800, 600),
            generation: ex.generation,
            scale: 1,
        });
        ex.wake(&mut ctx);
        let icon = ex.details.facts.icon.as_ref().expect("the thumbnail");
        assert_eq!((icon.width, icon.height), (48, 36));
        assert_eq!(icon.pixels[0], 0xff20_8040);
    }

    #[test]
    fn moving_the_selection_drops_the_last_ones_thumbnail_and_request() {
        let mut ctx = glass_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        for name in ["b.png", "c.png"] {
            std::fs::write(dir.path().join(name), "not really a png").expect("write");
        }
        let _ = ex.refresh(&mut ctx);
        ex.run(crate::commands::Command::Mode(Mode::Details), &mut ctx);
        let pick = |ex: &mut Explorer, ctx: &mut Ctx, name: &str| {
            let i = index_of(ex, name);
            ex.sv.selection.set = [i].into();
            ex.refresh_chrome(ctx);
            (i, ex.items[i].path.clone())
        };
        let (a, a_path) = pick(&mut ex, &mut ctx, "a.png");
        ex.thumbs.deliver(Done {
            sized: true,
            path: a_path.clone(),
            thumb: Canvas::new(94, 71),
            dims: (800, 600),
            generation: ex.generation,
            scale: 1,
        });
        ex.wake(&mut ctx);
        assert!(ex.sv.entries[a].thumb.is_some());

        let (_, b_path) = pick(&mut ex, &mut ctx, "b.png");
        assert!(
            ex.sv.entries[a].thumb.is_none(),
            "the last one's thumbnail goes"
        );
        let (_, c_path) = pick(&mut ex, &mut ctx, "c.png");
        assert!(
            !ex.thumbs.asked(&b_path, 1),
            "a row passed over is not decoded"
        );
        assert!(ex.thumbs.asked(&c_path, 1));
    }

    #[test]
    fn a_thumbnail_answering_after_the_selection_left_its_picture_is_dropped() {
        let mut ctx = glass_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        ex.run(crate::commands::Command::Mode(Mode::Details), &mut ctx);
        let a = index_of(&ex, "a.png");
        ex.sv.selection.set = [a].into();
        ex.refresh_chrome(&mut ctx);
        let asked_at = ex.generation;
        ex.sv.selection.set = [index_of(&ex, "b.txt")].into();
        ex.refresh_chrome(&mut ctx);
        ex.thumbs.deliver(Done {
            sized: true,
            path: ex.items[a].path.clone(),
            thumb: Canvas::new(94, 71),
            dims: (800, 600),
            generation: asked_at,
            scale: 1,
        });
        ex.wake(&mut ctx);
        assert!(ex.sv.entries[a].thumb.is_none());
    }

    /// A new text size fetches the breadcrumb's place icon again at the size the field grew to.
    #[test]
    fn a_text_size_switch_grows_the_crumbs_place_icon() {
        let root = tempfile::tempdir().expect("a temp dir");
        let mut ctx = test_ctx();
        ctx.icons = chrome_theme(root.path());
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.follow_scale(1, &mut ctx);
        let worn = |ex: &Explorer| ex.navrow.crumbs.icon().map(|c| c.width);
        assert_eq!(worn(&ex), Some(16));
        ctx.theme = ctx.theme.with_text_size(200);
        ex.follow_scale(1, &mut ctx);
        let grown = reprisekit::controls::addressbar::field_icon_px(ctx.theme.text);
        assert!(grown > 16, "the field grows its icon");
        assert_eq!(worn(&ex), Some(grown as u32));
    }

    /// A theme carrying every name the window's chrome asks for, each a flat square at 16, 24,
    /// 32 and 48 px.
    fn chrome_theme(root: &Path) -> reprisekit::icontheme::IconCache {
        const NAMES: &str = "go-previous go-next go-up go-jump folder folder-open view-list \
             user-desktop folder-documents user-home computer user-trash user-trash-full \
             folder-new folder-remote folder-copy edit-copy edit-cut edit-delete edit-rename \
             edit-undo mail-send preferences-system system-software-install web-browser \
             drive-harddisk drive-removable-media media-optical document-properties";
        let theme = root.join("flat");
        let dirs = ["16x16/apps", "24x24/apps", "32x32/apps", "48x48/apps"];
        let mut index = format!("[Icon Theme]\nName=Flat\nDirectories={}\n", dirs.join(","));
        for (d, px) in dirs.iter().zip([16u32, 24, 32, 48]) {
            index += &format!("\n[{d}]\nSize={px}\nType=Fixed\n");
            std::fs::create_dir_all(theme.join(d)).expect("mkdir");
            let mut c = Canvas::new(px, px);
            c.pixels.fill(0xff20_8040);
            let png = reprisekit::raster::to_png(&c);
            for name in NAMES.split_whitespace() {
                std::fs::write(theme.join(d).join(format!("{name}.png")), &png).expect("write");
            }
        }
        std::fs::write(theme.join("index.theme"), index).expect("write");
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
            "flat",
            &[root.to_path_buf()],
        ))
    }

    /// The scales of every icon the toolbar, address bar, Folders tree, status bar and task pane
    /// wear.
    fn chrome_scales(ex: &Explorer) -> Vec<i32> {
        fn tree(nodes: &[reprisekit::controls::treeview::Node], out: &mut Vec<i32>) {
            for n in nodes {
                out.extend(
                    [&n.icon, &n.open_icon]
                        .into_iter()
                        .flatten()
                        .map(Canvas::scale),
                );
                tree(&n.children, out);
            }
        }
        let mut out = Vec::new();
        for item in &ex.toolbar.items {
            if let reprisekit::controls::toolbar::Item::Button { icon, .. }
            | reprisekit::controls::toolbar::Item::DropButton { icon, .. } = item
            {
                out.extend(icon.as_ref().map(Canvas::scale));
            }
        }
        let a = &ex.address;
        out.extend(
            a.combo
                .items
                .iter()
                .filter_map(|i| i.icon.as_ref())
                .map(Canvas::scale),
        );
        out.extend(
            [&a.combo.icon, &a.go_icon]
                .into_iter()
                .flatten()
                .map(Canvas::scale),
        );
        tree(&ex.tree.roots, &mut out);
        out.extend(
            ex.status
                .panels
                .iter()
                .filter_map(|p| p.icon.as_ref())
                .map(Canvas::scale),
        );
        for s in &ex.taskpane.sections {
            if let taskpane::Body::Links(rows) = &s.body {
                out.extend(
                    rows.iter()
                        .filter_map(|r| r.icon.as_ref())
                        .map(Canvas::scale),
                );
            }
        }
        out
    }

    #[test]
    fn an_icon_installed_while_listed_shows_once_the_theme_reloads() {
        let art = tempfile::tempdir().expect("a temp dir");
        let (root, folder) = (art.path().join("icons"), art.path().join("folder"));
        let apps = root.join("flat/16x16/apps");
        std::fs::create_dir_all(&apps).expect("mkdir");
        std::fs::create_dir_all(&folder).expect("mkdir");
        let index = "[Icon Theme]\nName=flat\nDirectories=16x16/apps\n\n[16x16/apps]\nSize=16\nType=Fixed\n";
        std::fs::write(root.join("flat/index.theme"), index).expect("write");
        reprisefs::apps::write_launcher(
            &folder.join("app.desktop"),
            "[Desktop Entry]\nType=Application\nName=App\nExec=true\nIcon=reprise-test-app\n",
        )
        .expect("write");
        let mut ctx = test_ctx();
        ctx.icons = reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
            "flat",
            &[root],
        ));
        let mut ex = crate::tests::test_explorer(Place::Folder(folder), &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.sv.entries.len() == 1);
        ex.follow_scale(1, &mut ctx);
        let installed = |ex: &Explorer| {
            (ex.sv.entries.first())
                .and_then(|e| e.icon48.as_ref())
                .is_some_and(|c| c.pixels.contains(&0xffff_00ff))
        };
        assert!(
            ex.sv.entries[0].icon48.is_some() && !installed(&ex),
            "not installed yet: Reprise's own picture"
        );
        let mut c = Canvas::new(16, 16);
        c.pixels.fill(0xffff_00ff);
        let png = reprisekit::raster::to_png(&c);
        std::fs::write(apps.join("reprise-test-app.png"), png).expect("write");
        ctx.icons.reload();
        ex.follow_scale(1, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, installed);
    }

    /// A folder of cold SVG icons lists before any decode: the list and the Folders pane wear
    /// blank stand-ins, then their icons once they land. A folder whose own icon decodes at no
    /// size wears the plain folder in both, the list read again for it.
    #[test]
    fn cold_svg_icons_land_on_the_list_and_tree_and_a_broken_own_icon_gives_way() {
        const FOLDER: u32 = 0xff20_40c0;
        const TEXT: u32 = 0xffc0_4020;
        let art = tempfile::Builder::new()
            .prefix("tree")
            .tempdir()
            .expect("a temp dir shown in the tree");
        let (root, folder) = (art.path().join("icons"), art.path().join("folder"));
        let places = root.join("svg/scalable/places");
        std::fs::create_dir_all(&places).expect("mkdir");
        let index = "[Icon Theme]\nName=svg\nDirectories=scalable/places\n\n[scalable/places]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n";
        std::fs::write(root.join("svg/index.theme"), index).expect("write");
        for (name, argb) in [("folder", FOLDER), ("text-x-generic", TEXT)] {
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><rect width=\"48\" height=\"48\" fill=\"#{:06x}\"/></svg>",
                argb & 0xff_ffff
            );
            std::fs::write(places.join(format!("{name}.svg")), svg).expect("write");
        }
        std::fs::write(places.join("folder-music.svg"), "<svg").expect("write");
        std::fs::create_dir_all(folder.join("music")).expect("mkdir");
        // No glob knows the name, so the file wears text-x-generic and no parent type's icon.
        std::fs::write(folder.join("notes.zzq"), "x").expect("write");
        reprisefs::meta::set_folder_icon(&folder.join("music"), Some("folder-music"))
            .expect("own icon");
        let mut ctx = test_ctx();
        ctx.icons = reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
            "svg",
            &[root],
        ));
        let mut ex = crate::tests::test_explorer(Place::Folder(folder.clone()), &mut ctx);
        let worn = |ex: &Explorer, name: &str| -> Vec<u32> {
            let e = ex.sv.entries.iter().find(|e| e.name == name).expect(name);
            [&e.icon, &e.icon32, &e.icon48]
                .into_iter()
                .flatten()
                .map(|c| c.get(c.width as i32 / 2, c.height as i32 / 2))
                .collect()
        };
        let music = Place::Folder(folder.join("music"));
        let node = |ex: &Explorer| -> Option<u32> {
            let path = ex.tree_path_of(&music).expect("music's node");
            let icon = ex.tree.node(&path)?.icon.as_ref()?;
            Some(icon.get(8, 8))
        };
        for name in ["music", "notes.zzq"] {
            let w = worn(&ex, name);
            assert!(!w.is_empty() && w.iter().all(|&p| p == 0), "{name}: {w:x?}");
        }
        assert_eq!(
            node(&ex),
            Some(0),
            "the tree's music wears a blank stand-in"
        );

        let landed = |ex: &Explorer| {
            let w = worn(ex, "music");
            !w.is_empty() && w.iter().all(|&p| p == FOLDER) && node(ex) == Some(FOLDER)
        };
        // The list read again for music asks for the plain folder, which lands a wake later.
        for _ in 0..500 {
            repriseapp::iconjobs::decode_now(&mut ctx.icons);
            ex.wake(&mut ctx);
            if landed(&ex) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            landed(&ex),
            "music wears the plain folder in the list and the tree"
        );
        let w = worn(&ex, "notes.zzq");
        assert!(!w.is_empty() && w.iter().all(|&p| p == TEXT), "{w:x?}");
    }

    /// A theme in `root` of flat-colour SVGs `drawn`, and of `broken` SVGs that never decode.
    pub(crate) fn svg_theme(
        root: &Path,
        drawn: &[(&str, u32)],
        broken: &[&str],
    ) -> reprisekit::icontheme::IconCache {
        let dir = root.join("svg/scalable/places");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let index = "[Icon Theme]\nName=svg\nDirectories=scalable/places\n\n[scalable/places]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n";
        std::fs::write(root.join("svg/index.theme"), index).expect("write");
        for (name, argb) in drawn {
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><rect width=\"48\" height=\"48\" fill=\"#{:06x}\"/></svg>",
                argb & 0xff_ffff
            );
            std::fs::write(dir.join(format!("{name}.svg")), svg).expect("write");
        }
        for name in broken {
            std::fs::write(dir.join(format!("{name}.svg")), "<svg").expect("write");
        }
        let theme = reprisekit::icontheme::IconTheme::load("svg", &[root.to_path_buf()]);
        reprisekit::icontheme::IconCache::new(theme)
    }

    /// The middle pixel of `icon`.
    pub(crate) fn mid(icon: &Option<Canvas>) -> Option<u32> {
        icon.as_ref()
            .map(|c| c.get(c.width as i32 / 2, c.height as i32 / 2))
    }

    /// Decodes what `ctx.icons` wanted and wakes `ex`, until `done` holds, for at most 5 s.
    #[track_caller]
    pub(crate) fn land_until(ex: &mut Explorer, ctx: &mut Ctx, done: impl Fn(&Explorer) -> bool) {
        for _ in 0..500 {
            if done(ex) {
                return;
            }
            repriseapp::iconjobs::decode_now(&mut ctx.icons);
            ex.wake(ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the icons landed within 5 s");
    }

    /// A window on a theme of cold SVGs opens with blank stand-ins on its toolbar, address bar and
    /// status bar, and wears its icons once they land. The go button's first name decodes at no
    /// size and gives way to its second.
    #[test]
    fn cold_svg_chrome_icons_land_and_a_broken_name_gives_way() {
        use reprisekit::controls::toolbar;
        const BACK: u32 = 0xff20_40c0;
        const NEXT: u32 = 0xff40_c020;
        const COMPUTER: u32 = 0xffc0_4020;
        const FOLDER: u32 = 0xff80_8020;
        let (art, dir) = (tempfile::tempdir(), tempfile::tempdir());
        let (art, dir) = (art.expect("a temp dir"), dir.expect("a temp dir"));
        let mut ctx = test_ctx();
        let drawn = [
            ("go-previous", BACK),
            ("go-next", NEXT),
            ("computer", COMPUTER),
            ("folder", FOLDER),
        ];
        ctx.icons = svg_theme(art.path(), &drawn, &["go-jump"]);
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().into()), &mut ctx);
        let worn = |ex: &Explorer| {
            let back = match &ex.toolbar.items[0] {
                toolbar::Item::DropButton { icon, .. } => mid(icon),
                _ => None,
            };
            let zone = ex.status.panels.iter().find_map(|p| mid(&p.icon));
            let address = (mid(&ex.address.combo.icon), mid(&ex.address.go_icon));
            (back, address, zone)
        };
        assert_eq!(
            worn(&ex),
            (Some(0), (Some(0), Some(0)), Some(0)),
            "blank stand-ins"
        );
        let want = (Some(BACK), (Some(FOLDER), Some(NEXT)), Some(COMPUTER));
        land_until(&mut ex, &mut ctx, |ex| worn(ex) == want);
        assert_eq!(worn(&ex), want);
    }

    /// A folder's sheet waits for its cold SVG icons and goes up once they land. Its own icon
    /// decodes at no size and gives way to the standard folder on General and Customize; a
    /// broken name leaves Change Icon's list once it lands.
    #[test]
    fn a_sheet_goes_up_once_its_cold_icons_land_and_a_broken_own_icon_gives_way() {
        use reprisekit::controls::form::{self, Control};
        use reprisekit::controls::{filesheet, propsheet};
        const FOLDER: u32 = 0xff20_40c0;
        let (art, dir) = (tempfile::tempdir(), tempfile::tempdir());
        let (art, dir) = (art.expect("a temp dir"), dir.expect("a temp dir"));
        let music = dir.path().join("music");
        std::fs::create_dir(&music).expect("mkdir");
        reprisefs::meta::set_folder_icon(&music, Some("folder-music")).expect("own icon");
        let mut ctx = test_ctx();
        let broken = ["folder-music", "folder-pictures"];
        ctx.icons = svg_theme(art.path(), &[("folder", FOLDER)], &broken);
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().into()), &mut ctx);
        ex.open_properties(&music, "music", "music", &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.props_due.is_some());
        assert!(ex.props.is_none(), "the sheet waits for its icons");

        land_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
        let p = ex.props.as_ref().expect("the sheet went up");
        let picture = |id: &str| {
            (p.sheet.pages.iter()).find_map(|page| match page.item(id).map(|i| &i.control) {
                Some(Control::Picture { canvas, .. }) => Some(mid(canvas)),
                _ => None,
            })
        };
        for id in ["icon", filesheet::CUSTOM_ICON, filesheet::CUSTOM_PREVIEW] {
            assert_eq!(picture(id), Some(Some(FOLDER)), "{id}");
        }

        let customize = (p.sheet.pages.iter())
            .position(|page| page.item(filesheet::CHANGE_ICON).is_some())
            .expect("a Customize page");
        let press = form::Event::Pressed(filesheet::CHANGE_ICON);
        ex.props_outcome(propsheet::Event::Page(customize, press), &mut ctx);
        let names = |ex: &Explorer| match ex.dialog() {
            Some(Dialog::ChangeIcon { form, .. }) => {
                match form.item(filesheet::CHANGE_ICON_LIST).map(|i| &i.control) {
                    Some(Control::IconList(list)) => list.names.clone(),
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
        assert!(names(&ex).iter().any(|n| n == "folder-pictures"));
        land_until(&mut ex, &mut ctx, |ex| {
            !names(ex).iter().any(|n| n == "folder-pictures")
        });
        assert_eq!(names(&ex), ["folder-music", "folder"], "the pick stays");
    }

    /// A read left behind would keep a closed window's process up till its icons land.
    #[test]
    fn closing_a_sheet_drops_its_read_after_apply_still_waiting_for_icons() {
        use reprisekit::controls::form::{Control, Item};
        use reprisekit::controls::{filesheet, propsheet};
        const FOLDER: u32 = 0xff20_40c0;
        let [art, cold, dir] = [(); 3].map(|_| tempfile::tempdir().expect("a temp dir"));
        let music = dir.path().join("music");
        std::fs::create_dir(&music).expect("mkdir");
        let mut ctx = test_ctx();
        ctx.icons = svg_theme(art.path(), &[("folder", FOLDER)], &[]);
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().into()), &mut ctx);
        ex.open_properties(&music, "music", "music", &mut ctx);
        land_until(&mut ex, &mut ctx, |ex| ex.props.is_some());

        ctx.icons = svg_theme(cold.path(), &[("folder", FOLDER)], &[]);
        let p = ex.props.as_mut().expect("the sheet");
        if let Some(Item {
            control: Control::Edit { edit, .. },
            ..
        }) = p.sheet.open_mut().item_mut(filesheet::NAME)
        {
            *edit = reprisekit::textedit::TextEdit::new("tunes", false);
        }
        ex.props_outcome(propsheet::Event::Apply, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.props_due.is_some());
        assert!(
            dir.path().join("tunes").is_dir(),
            "Apply renamed the folder"
        );

        ex.props_outcome(propsheet::Event::Cancel, &mut ctx);
        assert!(!ex.sheets_left(), "the read went with its sheet");
    }

    #[test]
    fn a_new_draw_scale_fetches_the_chrome_icons_again() {
        let art = tempfile::tempdir().expect("a temp dir");
        let mut ctx = test_ctx();
        ctx.icons = chrome_theme(art.path());
        let (_dir, mut ex) = explorer(&mut ctx);
        ex.follow_scale(1, &mut ctx);
        let at_1 = chrome_scales(&ex);
        assert!(at_1.len() > 15, "the chrome wears {} icons", at_1.len());
        assert!(at_1.iter().all(|&s| s == 1));

        ctx.icons.set_scale(2);
        ex.follow_scale(2, &mut ctx);
        let at_2 = chrome_scales(&ex);
        assert_eq!(at_2.len(), at_1.len());
        let left = at_2.iter().filter(|&&s| s != 2).count();
        assert_eq!(left, 0, "of {} icons, these stay at scale 1", at_2.len());

        ctx.icons.set_scale(1);
        ex.follow_scale(1, &mut ctx);
        assert_eq!(chrome_scales(&ex), at_1);
    }

    /// A place still being read leaves the window on the listing before, refreshes included,
    /// and shows once the read answers.
    #[test]
    fn a_late_listing_lands_and_the_one_before_stays_until_then() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let sub = dir.path().join("sub");
        std::fs::write(sub.join("inner.txt"), "x").expect("write");
        let place = Place::Folder(sub);
        let read = ex.reader(place.clone(), &ctx).0;
        let (answer, gate) = std::sync::mpsc::channel::<()>();
        ex.reading = Some(crate::Reading {
            key: (place.clone(), ex.folders.show_hidden, ctx.icons.scale()),
            begun: 0,
            job: repriseapp::listjob::Job::spawn(None, move || {
                gate.recv().ok();
                read()
            }),
            again: false,
            after: Vec::new(),
            fresh: false,
        });
        let before = ex.place.clone();

        assert_eq!(ex.refresh(&mut ctx), Reply::none(), "the read is newer");
        assert_eq!(ex.place, before);
        index_of(&ex, "a.png");

        answer.send(()).expect("send");
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.place == place);
        assert_eq!(ex.place, place);
        index_of(&ex, "inner.txt");
        assert!(ex.reading.is_none());
    }

    #[test]
    fn a_visit_back_to_a_folder_left_mid_read_joins_that_read() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let home = ex.place.clone();
        let place = Place::Folder(dir.path().join("sub"));
        let before = (ex.reader(place.clone(), &ctx).0)();
        let (answer, gate) = std::sync::mpsc::channel::<()>();
        ex.reading = Some(crate::Reading {
            key: (place.clone(), ex.folders.show_hidden, ctx.icons.scale()),
            begun: 0,
            job: repriseapp::listjob::Job::spawn(None, move || {
                gate.recv().ok();
                before
            }),
            again: false,
            after: Vec::new(),
            fresh: false,
        });

        ex.go(home.clone(), &mut ctx);
        assert!(ex.reading.is_none());
        assert_eq!(ex.left.len(), 1, "the read left behind is kept");

        std::fs::write(dir.path().join("sub/late.txt"), "x").expect("write");
        answer.send(()).expect("send");
        ex.go(place.clone(), &mut ctx);
        assert_eq!(ex.place, place);
        assert!(ex.left.is_empty());
        assert!(
            ex.items.iter().all(|it| it.name != "late.txt"),
            "the visit is answered by the read it joined"
        );
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        index_of(&ex, "late.txt");
    }

    #[test]
    fn a_refresh_of_a_folder_being_read_waits_on_that_read_then_reads_it_once_more() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let place = ex.place.clone();
        let before = (ex.reader(place.clone(), &ctx).0)();
        ex.reading = Some(crate::Reading {
            key: (place, ex.folders.show_hidden, ctx.icons.scale()),
            begun: 0,
            job: repriseapp::listjob::Job::spawn(None, move || before),
            again: false,
            after: Vec::new(),
            fresh: false,
        });
        std::fs::write(dir.path().join("late.txt"), "x").expect("write");

        ex.refresh(&mut ctx);
        assert!(
            ex.items.iter().all(|it| it.name != "late.txt"),
            "the read in flight answers the refresh"
        );
        assert!(ex.reading.is_some(), "a read started after the refresh");
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        index_of(&ex, "late.txt");
        assert!(ex.reading.is_none(), "the second read leaves none behind");
    }

    #[test]
    fn a_new_draw_scale_swaps_the_list_icons_and_keeps_the_selection() {
        const OWN: u32 = 0xff80_20a0;
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let art = tempfile::tempdir().expect("a temp dir");
        let own = art.path().join("own.png");
        let mut c = Canvas::new(96, 96);
        c.pixels.fill(OWN);
        std::fs::write(&own, reprisekit::raster::to_png(&c)).expect("write");
        let directory = format!("[Desktop Entry]\nIcon={}\n", own.display());
        std::fs::write(dir.path().join("sub/.directory"), directory).expect("write");
        ex.refresh(&mut ctx);
        let sub = dir.path().join("sub");
        ex.select_paths(std::slice::from_ref(&sub));
        ex.follow_scale(1, &mut ctx);
        let drawn = |ex: &Explorer| {
            let e = &ex.sv.entries[index_of(ex, "sub")];
            [&e.icon, &e.icon32, &e.icon48].map(|c| {
                c.as_ref().map(|c| {
                    let mid = c.get(c.width as i32 / 2, c.height as i32 / 2);
                    (c.scale(), c.device_size().0, mid)
                })
            })
        };
        assert_eq!(drawn(&ex)[2], Some((1, 48, OWN)));

        ctx.icons.set_scale(2);
        ex.follow_scale(2, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            drawn(ex)[0].is_some_and(|(scale, ..)| scale == 2)
        });
        assert_eq!(
            drawn(&ex),
            [Some((2, 32, OWN)), Some((2, 64, OWN)), Some((2, 96, OWN))]
        );
        assert_eq!(ex.selected_paths(), [sub], "the folder is not listed again");
    }

    #[test]
    fn a_text_size_change_fetches_the_list_icons_at_the_grown_column() {
        const OWN: u32 = 0xff80_20a0;
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let art = tempfile::tempdir().expect("a temp dir");
        let own = art.path().join("own.png");
        let mut c = Canvas::new(96, 96);
        c.pixels.fill(OWN);
        std::fs::write(&own, reprisekit::raster::to_png(&c)).expect("write");
        let directory = format!("[Desktop Entry]\nIcon={}\n", own.display());
        std::fs::write(dir.path().join("sub/.directory"), directory).expect("write");
        ex.refresh(&mut ctx);
        ex.follow_scale(1, &mut ctx);
        let list = |ex: &Explorer| {
            let e = &ex.sv.entries[index_of(ex, "sub")];
            e.icon.as_ref().map(|c| (c.width, c.get(4, 4)))
        };
        assert_eq!(list(&ex), Some((16, OWN)));

        ctx.theme = reprisekit::theme::Theme::default().with_text_size(150);
        ex.follow_scale(1, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            list(ex).is_some_and(|(w, _)| w == 25)
        });
        assert_eq!(list(&ex), Some((25, OWN)));
    }

    #[test]
    fn a_new_draw_scale_fetches_a_folders_own_icon_in_the_tree_again() {
        const OWN: u32 = 0xff20_80a0;
        let dir = tempfile::Builder::new()
            .prefix("tree")
            .tempdir()
            .expect("a temp dir shown in the tree");
        let own = dir.path().join("own.png");
        let mut c = Canvas::new(32, 32);
        c.pixels.fill(OWN);
        std::fs::write(&own, reprisekit::raster::to_png(&c)).expect("write");
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).expect("mkdir");
        let directory = format!("[Desktop Entry]\nIcon={}\n", own.display());
        std::fs::write(sub.join(".directory"), directory).expect("write");
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let worn = |ex: &Explorer| {
            let path = ex.tree_path_of(&Place::Folder(sub.clone()))?;
            let icon = ex.tree.node(&path)?.icon.clone()?;
            Some((icon.scale(), icon.device_size().0, icon.get(8, 8)))
        };
        assert_eq!(worn(&ex), Some((1, 16, OWN)));
        ctx.icons.set_scale(2);
        ex.follow_scale(2, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            worn(ex).is_some_and(|(scale, ..)| scale == 2)
        });
        assert_eq!(worn(&ex), Some((2, 32, OWN)));
    }

    #[test]
    fn a_text_size_change_fetches_the_trees_icons_at_the_grown_column() {
        const OWN: u32 = 0xff20_80a0;
        let dir = tempfile::Builder::new()
            .prefix("tree")
            .tempdir()
            .expect("a temp dir shown in the tree");
        let own = dir.path().join("own.png");
        let mut c = Canvas::new(64, 64);
        c.pixels.fill(OWN);
        std::fs::write(&own, reprisekit::raster::to_png(&c)).expect("write");
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).expect("mkdir");
        let directory = format!("[Desktop Entry]\nIcon={}\n", own.display());
        std::fs::write(sub.join(".directory"), directory).expect("write");
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let worn = |ex: &Explorer| {
            let path = ex.tree_path_of(&Place::Folder(sub.clone()))?;
            let icon = ex.tree.node(&path)?.icon.clone()?;
            Some((icon.width, icon.get(8, 8)))
        };
        assert_eq!(worn(&ex), Some((16, OWN)));
        ctx.theme = reprisekit::theme::Theme::default().with_text_size(200);
        ex.follow_scale(1, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            worn(ex).is_some_and(|(w, c)| w == 32 && c == OWN)
        });
        assert_eq!(worn(&ex), Some((32, OWN)), "32 px at 200% text");
        ctx.theme = reprisekit::theme::Theme::default();
        ex.follow_scale(1, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            worn(ex).is_some_and(|(w, c)| w == 16 && c == OWN)
        });
        assert_eq!(worn(&ex), Some((16, OWN)), "16 px back at 100%");
    }

    #[test]
    fn a_special_folder_wears_its_icon_in_the_tree_at_every_scale() {
        const MUSIC: u32 = 0xff30_9050;
        let dir = tempfile::Builder::new()
            .prefix("tree")
            .tempdir()
            .expect("a temp dir shown in the tree");
        let theme = dir.path().join("icons/t");
        for side in [16, 32] {
            let places = theme.join(format!("{side}x{side}/places"));
            std::fs::create_dir_all(&places).expect("mkdir");
            let mut c = Canvas::new(side, side);
            c.pixels.fill(MUSIC);
            let png = reprisekit::raster::to_png(&c);
            std::fs::write(places.join("folder-music.png"), png).expect("write");
        }
        let index = "[Icon Theme]\nName=T\nDirectories=16x16/places,32x32/places\n\n\
            [16x16/places]\nSize=16\nType=Fixed\n\n[32x32/places]\nSize=32\nType=Fixed\n";
        std::fs::write(theme.join("index.theme"), index).expect("write");
        let music = dir.path().join("Music");
        std::fs::create_dir(&music).expect("mkdir");
        let mut ctx = test_ctx();
        ctx.icons = reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
            "t",
            &[dir.path().join("icons")],
        ));
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.specials = vec![(music.clone(), "folder-music")];
        ex.refill_tree_node(&Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let worn = |ex: &Explorer| {
            let path = ex.tree_path_of(&Place::Folder(music.clone()))?;
            let icon = ex.tree.node(&path)?.icon.clone()?;
            Some((icon.scale(), icon.device_size().0, icon.get(8, 8)))
        };
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| worn(ex).is_some());
        assert_eq!(worn(&ex), Some((1, 16, MUSIC)));
        ctx.icons.set_scale(2);
        ex.follow_scale(2, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            worn(ex).is_some_and(|(scale, ..)| scale == 2)
        });
        assert_eq!(worn(&ex), Some((2, 32, MUSIC)));
    }

    #[test]
    fn a_refresh_keeps_the_thumbnails_of_unchanged_images() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        std::fs::write(dir.path().join("c.png"), "not a png either").expect("write");
        ex.refresh(&mut ctx);
        for name in ["a.png", "c.png"] {
            ex.thumbs.deliver(Done {
                sized: true,
                path: dir.path().join(name),
                thumb: Canvas::new(4, 3),
                dims: (800, 600),
                generation: ex.generation,
                scale: 1,
            });
        }
        ex.wake(&mut ctx);

        std::fs::write(dir.path().join("c.png"), "a longer body than before").expect("write");
        std::fs::write(dir.path().join("d.txt"), "new").expect("write");
        ex.refresh(&mut ctx);

        let a = index_of(&ex, "a.png");
        assert!(
            ex.sv.entries[a].thumb.is_some(),
            "a.png keeps its thumbnail"
        );
        assert_eq!(ex.sv.entries[a].detail[0], "800 x 600");
        assert!(ex.image_dims.contains_key(&dir.path().join("a.png")));
        let c = index_of(&ex, "c.png");
        assert!(
            ex.sv.entries[c].thumb.is_none(),
            "c.png changed, so it has no thumbnail"
        );
        assert!(!ex.image_dims.contains_key(&dir.path().join("c.png")));
    }

    /// A picture turned, taken back and turned the other way within a second has its size and date
    /// again, and asks for its thumbnail anew.
    #[test]
    fn a_picture_written_over_with_its_size_and_date_loses_its_thumbnail() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let path = dir.path().join("a.png");
        ex.thumbs.deliver(picture_done(&ex, &path));
        ex.wake(&mut ctx);
        let thumb = |ex: &Explorer| ex.sv.entries[index_of(ex, "a.png")].thumb.is_some();
        assert!(thumb(&ex));

        let was = std::fs::metadata(&path).expect("stat");
        let beside = dir.path().join("a.tmp");
        std::fs::write(&beside, vec![b'#'; was.len() as usize]).expect("write");
        let f = std::fs::File::options().write(true).open(&beside);
        (f.expect("open").set_modified(was.modified().expect("date"))).expect("date it");
        std::fs::rename(&beside, &path).expect("rename");
        ex.refresh(&mut ctx);
        let it = &ex.items[index_of(&ex, "a.png")];
        assert_eq!(it.size, was.len());
        assert!(!thumb(&ex));
    }

    fn picture_done(ex: &Explorer, path: &Path) -> Done {
        Done {
            sized: true,
            path: path.to_path_buf(),
            thumb: Canvas::new(94, 71),
            dims: (800, 600),
            generation: ex.generation,
            scale: 1,
        }
    }

    /// The entries whose cells the view shows.
    fn on_view(ex: &Explorer, ctx: &Ctx) -> usize {
        let sl = ex.view_layout(ex.layout(ctx).view, ctx);
        (sl.cells.iter())
            .filter(|c| !c.intersect(&sl.body).is_empty())
            .count()
    }

    #[test]
    fn thumbnail_requests_follow_the_view() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for i in 0..5000 {
            std::fs::write(dir.path().join(format!("{i:04}.png")), "x").expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.show_mode(Mode::Thumbnails, &mut ctx);
        let paths: Vec<PathBuf> = ex.items.iter().map(|it| it.path.clone()).collect();
        assert_eq!(paths.len(), 5000);
        let asked = |ex: &Explorer| -> Vec<PathBuf> {
            (paths.iter())
                .filter(|p| ex.thumbs.asked(p, 1))
                .cloned()
                .collect()
        };
        let shown = on_view(&ex, &ctx);
        let near = 4 * shown;
        assert!(shown > 0);
        assert!(asked(&ex).len() <= near, "{} asked", asked(&ex).len());
        assert!(
            ex.thumbs.asked(&paths[0], 1),
            "the first picture is asked for"
        );
        assert!(!ex.thumbs.asked(&paths[4999], 1), "the last one waits");

        let mut held_most = 0;
        loop {
            for path in asked(&ex) {
                ex.thumbs.deliver(picture_done(&ex, &path));
            }
            ex.wake(&mut ctx);
            held_most = held_most.max(shellview::thumb_bytes(&ex.sv));
            let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
            if !shellview::page(&mut ex.sv, 1, &sl) {
                break;
            }
            ex.request_thumbs(&ctx);
            let now = asked(&ex);
            assert!(now.len() <= near, "{} asked after a scroll", now.len());
        }
        assert!(
            ex.sv.entries[4999].thumb.is_some(),
            "the last picture shows"
        );
        assert!(
            held_most <= shellview::THUMB_BUDGET,
            "{held_most} bytes of thumbnails held"
        );
        assert!(ex.sv.entries[0].thumb.is_none(), "the first picture's went");
    }

    #[test]
    fn a_frame_for_a_part_of_the_window_asks_for_no_thumbnails() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        ex.thumbs.cancel_all(ex.generation);
        let path = dir.path().join("a.png");
        let mut app = crate::tests::window(ex);
        let (w, h) = ctx.size;
        let mut c = Canvas::new(w as u32, h as u32);
        let asked = |app: &crate::Lazy| {
            let ex = app.inner.as_ref().expect("the window");
            ex.thumbs.asked(&path, 1)
        };
        c.with_clip(reprisekit::raster::Rect::new(0, 0, w, h / 2), |c| {
            repriseapp::App::draw(&mut app, crate::MAIN, c, &ctx);
        });
        assert!(!asked(&app), "the whole frame before it asked");
        repriseapp::App::draw(&mut app, crate::MAIN, &mut c, &ctx);
        assert!(asked(&app));
    }

    #[test]
    fn tiles_keep_a_pictures_size_and_no_thumbnail() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        ex.show_mode(Mode::Tiles, &mut ctx);
        let path = dir.path().join("a.png");
        assert!(ex.thumbs.asked(&path, 1));
        ex.thumbs.deliver(picture_done(&ex, &path));
        ex.wake(&mut ctx);

        let a = index_of(&ex, "a.png");
        assert!(
            ex.sv.entries[a].thumb.is_none(),
            "Tiles draws the 48 px icon"
        );
        assert_eq!(ex.sv.entries[a].detail[0], "800 x 600");
        ex.request_thumbs(&ctx);
        assert!(
            !ex.thumbs.asked(&path, 1),
            "the size is not asked for again"
        );
    }

    #[test]
    fn an_appimage_in_details_asks_for_its_icon_once_until_it_changes() {
        let mut ctx = test_ctx();
        let _env = reprisebus::mutex::lock(&crate::tests::TRASH_ENV);
        let folder = reprisexdg::data_home().unwrap().join("thumbnailers");
        std::fs::create_dir_all(&folder).unwrap();
        let entry = "[Thumbnailer Entry]\nExec=/bin/true\nMimeType=application/vnd.appimage;\n";
        std::fs::write(folder.join("reprise-appimage.thumbnailer"), entry).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("tool.AppImage");
        std::fs::write(&tool, "x").unwrap();
        std::fs::write(dir.path().join("b.txt"), "text").unwrap();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse([
            "60:application/vnd.appimage:*.AppImage\n50:text/plain:*.txt\n",
        ]));
        ex.globs_landed = true;
        ex.show_mode(Mode::Details, &mut ctx);
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        // The list of thumbnailers another test read stands for a moment.
        let end = Instant::now() + Duration::from_secs(10);
        while !ex.items[index_of(&ex, "tool.AppImage")].thumbnailable() {
            assert!(Instant::now() < end, "the thumbnailer is listed");
            std::thread::sleep(Duration::from_millis(50));
        }
        ex.request_thumbs(&ctx);
        assert!(ex.thumbs.asked(&tool, 1));
        assert!(!ex.thumbs.asked(&dir.path().join("b.txt"), 1));

        ex.thumbs.deliver(picture_done(&ex, &tool));
        ex.wake(&mut ctx);
        ex.request_thumbs(&ctx);
        assert!(!ex.thumbs.asked(&tool, 1), "it holds no icon");

        let f = std::fs::File::options().write(true).open(&tool).unwrap();
        f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1))
            .unwrap();
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        ex.request_thumbs(&ctx);
        assert!(ex.thumbs.asked(&tool, 1), "a new file is asked about");
    }

    #[test]
    fn leaving_thumbnails_forgets_its_requests() {
        let mut ctx = test_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        let path = dir.path().join("a.png");
        assert!(ex.thumbs.asked(&path, 1));
        ex.show_mode(Mode::Details, &mut ctx);
        assert!(!ex.thumbs.asked(&path, 1), "Details decodes no thumbnail");
    }

    #[test]
    fn tiles_keep_the_thumbnail_of_the_picture_picked_in_thumbnails() {
        let mut ctx = glass_ctx();
        let (dir, mut ex) = explorer(&mut ctx);
        ex.refresh_chrome(&mut ctx);
        let path = dir.path().join("a.png");
        ex.thumbs.deliver(picture_done(&ex, &path));
        ex.wake(&mut ctx);
        let a = index_of(&ex, "a.png");
        ex.sv.selection.set = [a].into();
        ex.refresh_chrome(&mut ctx);
        ex.show_mode(Mode::Tiles, &mut ctx);
        assert!(
            ex.sv.entries[a].thumb.is_some(),
            "the details pane's picture stays"
        );
        assert!(!ex.thumbs.asked(&path, 1), "it is not decoded again");
    }
}
