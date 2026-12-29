use crate::fileops::PasteTo;
use crate::foldertree::{self, Fill, Kids, NodeRef};
use crate::menus;
use crate::place::Place;
use crate::sortphotos::Files;
use crate::window::Popup;
use crate::{Explorer, Follow, LIST_WAIT};
use repriseapp::iconjobs::IconWaits;
use repriseapp::listjob::Job;
use repriseapp::{Ctx, Reply};
use reprisefs::compress;
use reprisefs::itemmenu::{Facts, Kind, Verb};
use reprisefs::ops::DropOp;
use reprisefs::pins::Target;
use reprisefs::sendto::SendTo;
use reprisefs::subfolderwatch::SubfolderWatch;
use reprisekit::controls::treeview::{self, TreeView};
use std::path::{Path, PathBuf};
use std::time::Instant;

impl Explorer {
    /// Under the shell layout the navigation pane stands in for the tree
    /// ([`foldertree::build_nav`]).
    pub fn build_tree(&mut self, ctx: &mut Ctx) {
        // A read for the tree this one replaces would fill whichever node now stands for its place.
        self.filling.clear();
        self.tree_places.px = treeview::icon_px(ctx.theme.text);
        if reprisekit::look::client_glass(&ctx.theme, true).is_some() {
            let (favorites, groups) = self.nav_places();
            let world = self.tree_world();
            let (tree, places) = (&mut self.tree, &mut self.tree_places);
            let art = (world.px, world.scale);
            foldertree::build_nav(
                tree,
                places,
                &mut ctx.icons,
                favorites,
                groups,
                &world.drive_mounts,
                art,
                &world.specials,
            );
            return;
        }
        self.tree = TreeView::new(Vec::new(), treeview::Style::Explorer);
        foldertree::build(&mut self.tree, &mut self.tree_places, &mut ctx.icons);
        self.fill_node(vec![0], ctx);
    }

    /// A selection on a row that went follows the place shown.
    pub(crate) fn refill_favorites(&mut self, ctx: &mut Ctx) {
        if self.tree.style != treeview::Style::Nav {
            return;
        }
        let on_a_row =
            (self.tree.selected.as_ref()).is_some_and(|s| foldertree::is_favorite(&self.tree, s));
        let (favorites, _) = self.nav_places();
        let world = self.tree_world();
        self.keep_view(true, ctx, |ex, ctx| {
            foldertree::refill_favorites(
                &mut ex.tree,
                &mut ex.tree_places,
                &mut ctx.icons,
                favorites,
                &world.drive_mounts,
                (world.px, world.scale),
                &world.specials,
            );
            if on_a_row && ex.tree.selected.as_deref() == Some(&[0]) {
                let place = ex.place.clone();
                ex.tree_follow(&place, ctx);
            }
        });
        // They count visible rows, which the Favorites lead.
        (self.tree.hot, self.tree.drop_hilight, self.tree.over.row) = (None, None, None);
    }

    /// The navigation pane's Favorites and its groups, named. A bookmark's folder is listed whether
    /// or not it is there: nothing here stats a mount.
    pub(crate) fn nav_places(&self) -> (foldertree::Named, foldertree::Named) {
        let named = |p: Place| (self.title_of(&p), p);
        let downloads =
            crate::place::user_dirs().dir("DOWNLOAD", "Downloads").map(|d| Place::from_path(&d));
        let mut favorites: foldertree::Named =
            [Some(Place::Desktop), downloads].into_iter().flatten().map(named).collect();
        for f in self.favorites().iter() {
            if f.target.is_place() {
                let p = Place::of_target(&f.target, &self.shares.shares);
                if !favorites.iter().any(|(_, q)| *q == p) {
                    favorites.push((reprisefs::pins::shown_name(&f.target, &f.label), p));
                }
            }
        }
        let groups = [Place::Home, Place::Computer, Place::network(), Place::RecycleBin];
        (favorites, groups.into_iter().map(named).collect())
    }

    /// A read in flight for a place under `from` would land on no node, so the node standing for
    /// the new place is read again. The Documents node stays ([`foldertree::follow_rename`]), and
    /// so does its read.
    pub(crate) fn fills_follow_rename(&mut self, from: &Path, to: &Path, ctx: &mut Ctx) {
        let mut moved = Vec::new();
        self.filling.retain(|f| match f.node.0.renamed(from, to) {
            _ if f.node.0 == Place::Documents => true,
            Some(there) => {
                moved.push(there);
                false
            }
            None => true,
        });
        for place in moved {
            if let Some(path) = self.tree_path_of(&place) {
                self.fill_node(path, ctx);
            }
        }
    }

    /// Reads a Folders node's children on a thread. One that takes longer than [`LIST_WAIT`] (a
    /// dead mount) fills on a later wake ([`Explorer::take_fills`]), the node open and empty until then.
    pub fn fill_node(&mut self, path: Vec<usize>, ctx: &mut Ctx) {
        let Some(node) = self.node_at(&path) else {
            return;
        };
        if self.filling.iter().any(|f| f.node == node) {
            return;
        }
        let read = self.kids_reader(&path, node.0.clone());
        self.fill_from(node, read, ctx);
    }

    fn fill_from(
        &mut self,
        node: NodeRef,
        read: impl FnOnce() -> Kids + Send + 'static,
        ctx: &mut Ctx,
    ) {
        match self.read_job(ctx, read) {
            Ok(kids) => {
                self.fill_read(&node, kids, ctx);
                self.chase_landed(&node.0, ctx);
            }
            Err(job) => self.filling.push(Fill { node, job, again: false }),
        }
    }

    /// Reads every node holding children again, parents first, so what is open stays open.
    pub fn rescan_tree(&mut self, ctx: &mut Ctx) {
        for node in foldertree::filled(&self.tree, &self.tree_places) {
            // A parent read first may have dropped the node.
            if self.node_path(&node).is_none() {
                continue;
            }
            if let Some(f) = self.filling.iter_mut().find(|f| f.node == node) {
                f.again = true;
                continue;
            }
            let world = self.tree_world();
            let of = node.0.clone();
            let read = move || {
                foldertree::read_kids(
                    &of,
                    &world.inputs(),
                    &[],
                    (world.px, world.scale),
                    &world.specials,
                )
            };
            self.fill_from(node, read, ctx);
        }
    }

    /// Runs `work`, a change that nobody at the window asked for: what stands stays up until its
    /// reads land on a wake.
    pub(crate) fn unasked<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        self.waiting_until(Instant::now(), work)
    }

    /// Runs `work`, whose reads have until `end` together.
    pub(crate) fn waiting_until<T>(
        &mut self,
        end: Instant,
        work: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let was = self.wait_end;
        self.wait_end = Some(was.map_or(end, |was| was.min(end)));
        let done = work(self);
        self.wait_end = was;
        done
    }

    /// [`LIST_WAIT`], or what [`Explorer::waiting_until`] leaves of it; none while a test holds
    /// reads.
    pub(crate) fn list_wait(&self) -> std::time::Duration {
        let left = |end: Instant| end.saturating_duration_since(Instant::now());
        let wait = self.wait_end.map_or(LIST_WAIT, |end| LIST_WAIT.min(left(end)));
        if wait.is_zero() {
            return wait;
        }
        #[cfg(test)]
        {
            self.waits.set(self.waits.get() + 1);
            if self.held.is_some() || self.held_listings.is_some() {
                return std::time::Duration::ZERO;
            }
        }
        wait
    }

    /// Waits [`LIST_WAIT`]; a later answer (a dead mount) comes back as the job, for a wake to
    /// take.
    pub(crate) fn read_job<T: Send + 'static>(
        &self,
        ctx: &Ctx,
        read: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Job<T>> {
        let job = self.spawn_read(ctx, read);
        match job.wait(self.list_wait()) {
            Some(answer) => Ok(answer),
            None => Err(job),
        }
    }

    /// Wakes the window once `read` answers. While a test holds reads, it waits for the test's
    /// lock.
    pub(crate) fn spawn_read<T: Send + 'static>(
        &self,
        ctx: &Ctx,
        read: impl FnOnce() -> T + Send + 'static,
    ) -> Job<T> {
        #[cfg(test)]
        if let Some(gate) = self.held.clone() {
            return Job::spawn(Some(&ctx.wake), move || {
                drop(gate.read());
                read()
            });
        }
        Job::spawn(Some(&ctx.wake), read)
    }

    pub(crate) fn kids_reader(
        &self,
        path: &[usize],
        place: Place,
    ) -> impl FnOnce() -> Kids + Send + 'static {
        self.kids_reader_in(&self.tree, &self.tree_places, path, place)
    }

    /// For a node of another tree over this window's places (the Move/Copy picker's).
    pub(crate) fn kids_reader_in(
        &self,
        tree: &TreeView,
        places: &foldertree::Places,
        path: &[usize],
        place: Place,
    ) -> impl FnOnce() -> Kids + Send + 'static {
        let held: Vec<(Place, foldertree::Held)> = tree
            .node(path)
            .map(|n| foldertree::held_children(n, places).map(|(p, h)| (p.clone(), h)).collect())
            .unwrap_or_default();
        let world = foldertree::World { targets_only: places.targets_only, ..self.tree_world() };
        move || {
            let held: Vec<(&Place, foldertree::Held)> = held.iter().map(|(p, h)| (p, *h)).collect();
            foldertree::read_kids(
                &place,
                &world.inputs(),
                &held,
                (world.px, world.scale),
                &world.specials,
            )
        }
    }

    /// The children of each place of `chain` ([`foldertree::to_fill`]) for a thread, for
    /// [`foldertree::follow_read`].
    pub(crate) fn chain_reader(
        &self,
        places: &foldertree::Places,
        chain: Vec<Place>,
    ) -> impl FnOnce() -> foldertree::Chain + Send + 'static {
        let world = foldertree::World { targets_only: places.targets_only, ..self.tree_world() };
        move || {
            let inp = world.inputs();
            chain
                .into_iter()
                .map(|p| {
                    let kids = foldertree::read_kids(
                        &p,
                        &inp,
                        &[],
                        (world.px, world.scale),
                        &world.specials,
                    );
                    (p, kids)
                })
                .collect()
        }
    }

    pub(crate) fn tree_world(&self) -> foldertree::World {
        foldertree::World {
            scale: self.drawn_scale.max(1),
            px: self.tree_places.px,
            show_hidden: self.folders.show_hidden,
            drives: self.drives.clone(),
            volumes: self.volumes.clone(),
            shares: self.shares.shares.clone(),
            drive_mounts: self.drive_mounts.clone(),
            portable: self.portable.clone(),
            globs: self.globs.clone(),
            listings: self.archives.clone(),
            specials: self.specials.clone(),
            targets_only: false,
        }
    }

    /// Gives the path of the node filled. A filled Computer that now holds the mount the place is
    /// on takes the tree there ([`Explorer::refollow`]).
    fn fill_read(&mut self, node: &NodeRef, kids: Kids, ctx: &mut Ctx) -> Option<Vec<usize>> {
        let path = self.node_path(node)?;
        // The rows of a folder that the person just opened may push the pick out of view.
        let opened = self.tree.node(&path).is_some_and(|n| n.expanded && n.children.is_empty());
        let art = self.keep_view(!opened, ctx, |ex, ctx| {
            let (tree, places) = (&mut ex.tree, &mut ex.tree_places);
            foldertree::fill_with(tree, places, path.clone(), kids, &mut ctx.icons)
        });
        self.note_art(&node.0, art);
        if self.refollow && node.0 == Place::Computer && self.mount_listed() {
            self.refollow = false;
            let here = self.place.clone();
            self.tree_follow(&here, ctx);
        }
        Some(path)
    }

    /// Once the node a chase read again is filled, the tree follows the place it chases, once.
    fn chase_landed(&mut self, place: &Place, ctx: &mut Ctx) {
        let Some((target, short)) = self.chasing.as_mut() else {
            return;
        };
        if short.as_ref() != Some(place) {
            return;
        }
        *short = None;
        let target = target.clone();
        if target == self.place {
            self.tree_follow(&target, ctx);
        }
    }

    /// True when a late read ([`Explorer::fill_node`]) answered.
    pub(crate) fn take_fills(&mut self, ctx: &mut Ctx) -> bool {
        let mut done = Vec::new();
        self.filling.retain(|f| match f.job.take() {
            Some(kids) => {
                done.push((f.node.clone(), kids, f.again));
                false
            }
            None => true,
        });
        let filled = !done.is_empty();
        for (node, kids, again) in done {
            let landed = self.fill_read(&node, kids, ctx);
            match (again, landed) {
                (true, Some(path)) => self.fill_node(path, ctx),
                (true, None) => {}
                (false, _) => self.chase_landed(&node.0, ctx),
            }
        }
        filled
    }

    /// Watches the folders of the expanded nodes, so a subfolder or compressed folder made or
    /// removed outside the window refills them on a wake.
    pub(crate) fn sync_tree_watch(&mut self, ctx: &Ctx) {
        if !self.views() {
            return;
        }
        let dirs = foldertree::expanded_dirs(&self.tree, &self.tree_places);
        if dirs == self.tree_watched {
            return;
        }
        if self.tree_watch.is_none() && !dirs.is_empty() {
            let globs = self.globs.clone();
            let zips = move |name: &std::ffi::OsStr| foldertree::compressed_name(&globs, name);
            match SubfolderWatch::new(zips, ctx.wake.waking()) {
                Ok(w) => self.tree_watch = Some(w),
                Err(e) => log::warn!("no Folders tree watch: {e}"),
            }
        }
        self.tree_watched = dirs;
        if let Some(w) = self.tree_watch.as_mut() {
            let add = w.set(&self.tree_watched);
            if !add.is_empty() {
                drop(Job::spawn(None, move || add.run()));
            }
        }
    }

    pub fn place_of(&self, path: &[usize]) -> Option<Place> {
        foldertree::place_of(&self.tree, &self.tree_places, path)
    }

    pub(crate) fn node_at(&self, path: &[usize]) -> Option<NodeRef> {
        foldertree::node_at(&self.tree, &self.tree_places, path)
    }

    pub(crate) fn node_path(&self, node: &NodeRef) -> Option<Vec<usize>> {
        foldertree::landing(&self.tree, &self.tree_places, node)
    }

    /// None for a noted node ([`Explorer::note_node_subject`]) that cannot be pinned.
    pub(crate) fn subject_pin_dir(&self) -> Option<Target> {
        self.pin_dir_of(&self.node_subject.as_ref()?.0)
    }

    fn pin_dir_of(&self, place: &Place) -> Option<Target> {
        match place {
            Place::Computer | Place::RecycleBin => None,
            // A pinned share that is not connected.
            Place::Network(uri) => Some(Target::Uri(uri.clone())).filter(Target::is_place),
            place if self.unmounted_at(place).is_some() => None,
            place => place.path().map(Target::of),
        }
    }

    pub(crate) fn open_node_menu(
        &mut self,
        at: (i32, i32),
        by_keyboard: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let (menu, waits) = self.node_menu(ctx);
        self.popup = Some(Popup::new(at, menu, ctx, by_keyboard).waiting(waits));
        Reply::redraw()
    }

    /// The selected node's menu; its reads have one [`LIST_WAIT`] together. A zip whose name was
    /// not read by then is named without its number.
    pub fn node_menu(&mut self, ctx: &mut Ctx) -> (crate::commands::Menu, IconWaits) {
        self.note_node_subject();
        let path = self.tree.selected.clone().unwrap_or_default();
        let (expanded, has_children) =
            (self.tree.node(&path)).map_or((false, false), |n| (n.expanded, n.has_children));
        let place = self.place_of(&path);
        let pinned = (place.as_ref().and_then(|p| self.pin_dir_of(p)))
            .map(|dir| reprisefs::pins::is_pinned(&self.pinned(), &dir));
        let mut waits = IconWaits::default();
        let Some((dir, _)) = self.folder_at(&path) else {
            let drive = place.as_ref().and_then(|p| self.drive_node(p));
            let sheet = drive.is_some() || place == Some(Place::RecycleBin);
            let rows = drive.unwrap_or_default();
            let menu = menus::tree_menu(expanded, has_children, sheet, pinned, rows);
            return (menu, waits);
        };
        let (until, paths) = (Instant::now() + self.list_wait(), [dir]);
        let zip = self.spawn_read(ctx, {
            let paths = paths.clone();
            move || crate::extracting::zip_target(&paths)
        });
        let send_to = self.build_send_to(true, &mut waits, ctx);
        let zip = (zip.wait(until.saturating_duration_since(Instant::now())))
            .unwrap_or_else(|| compress::target(&paths, true, |_| false));
        let pictures = |place| crate::pane::is_pictures(&self.roots, place);
        let state = menus::MenuState {
            selection: 1,
            can_paste: repriseapp::clipboard().files,
            can_paste_image: repriseapp::clipboard().image,
            facts: Facts {
                sort_photos: place.as_ref().is_some_and(pictures),
                pinned,
                compress: zip.and_then(|c| Some(c.zip.file_name()?.to_string_lossy().into_owned())),
                no_bsdtar: !reprisefs::archive::has_bsdtar(),
                ..Facts::new(Kind::Folder)
            },
            local_paths: true,
            ..Default::default()
        };
        let renames = self.node_renames(&path);
        let menu = menus::tree_folder_menu(expanded, has_children, renames, &state, &send_to);
        (menu, waits)
    }

    /// `None` unless the node is one of Computer's drives or shares.
    pub(crate) fn drive_node(&self, place: &Place) -> Option<menus::DriveRows> {
        let Place::Folder(at) = place else {
            return None;
        };
        let mounted = self.drive_mounts.contains(at);
        (mounted || self.unmounted_at(place).is_some())
            .then(|| menus::DriveRows { disk_usage: mounted, eject: self.leaves_as_share(at) })
    }

    /// `None` for a node that is no drive.
    pub(crate) fn node_drive_properties(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let (place, _) = self.node_subject.clone()?;
        self.drive_node(&place)?;
        if let Some(crate::Unmounted::Volume(v)) = self.unmounted_at(&place) {
            return Some(self.open_volume_properties(*v, ctx));
        }
        let name = self.tree.node(&self.subject_node()?)?.label.clone();
        Some(self.open_properties(&place.path()?, &name, &name, ctx))
    }

    pub(crate) fn node_verb(&mut self, verb: Verb, ctx: &mut Ctx) -> Reply {
        let drive = (self.node_subject.as_ref().map(|(p, _)| p.clone()))
            .filter(|p| self.drive_node(p).is_some())
            .and_then(|p| p.path());
        if let Some(at) = drive {
            return match verb {
                Verb::DiskUsage => crate::commands::disk_usage(at),
                Verb::Eject => self.eject_noted(&at, ctx),
                _ => Reply::none(),
            };
        }
        let Some((dir, _)) = self.subject_folder() else {
            return Reply::none();
        };
        match verb {
            Verb::OpenInNewTab => self.open_in_new_tab(Place::Folder(dir), ctx),
            Verb::OpenInNewWindow => self.followed(Place::Folder(dir), Follow::NewWindow, ctx),
            Verb::DiskUsage => crate::commands::disk_usage(dir),
            Verb::OpenTerminal => self.open_terminal(&dir),
            Verb::SortPhotos => self.begin_sort_photos(Some(Files::In(dir)), ctx),
            Verb::Compress => self.zip_paths(vec![dir], ctx),
            Verb::Paste => {
                self.menu_paste = Some(PasteTo::Folder(dir, None));
                self.begin_paste_on_item(ctx)
            }
            Verb::CopyAsPath => {
                Reply { copy: Some(reprisefs::ops::shell_paths([dir.as_path()])), ..Reply::none() }
            }
            Verb::CreateShortcut => match dir.parent().map(Path::to_path_buf) {
                Some(parent) => self.put_all(&[dir], &parent, DropOp::Shortcut, None, ctx),
                None => Reply::none(),
            },
            _ => Reply::none(),
        }
    }

    pub(crate) fn node_send_to(&mut self, i: usize, ctx: &mut Ctx) -> Reply {
        let Some((dir, _)) = self.subject_folder() else {
            return Reply::none();
        };
        match self.send_to.get(i).map(|r| r.dest.clone()) {
            Some(SendTo::Zip) => self.zip_paths(vec![dir], ctx),
            // Greyed for a folder.
            Some(SendTo::Mail) | None => Reply::none(),
            Some(dest) => self.send_paths(dest, vec![dir], ctx),
        }
    }

    /// Notes the selected node as the one the node commands act on.
    pub(crate) fn note_node_subject(&mut self) {
        let selected = self.tree.selected.as_ref();
        self.node_subject = selected.and_then(|p| self.node_at(p));
        self.node_volume = (self.node_subject.as_ref())
            .and_then(|(place, _)| place.path())
            .and_then(|at| self.volume_at(&at).cloned());
    }

    /// The node noted ([`Explorer::note_node_subject`]), which a fill may have moved since.
    pub(crate) fn subject_node(&self) -> Option<Vec<usize>> {
        self.node_path(self.node_subject.as_ref()?)
    }

    /// [`Explorer::folder_at`] the noted node. Its folder is not looked at: it may sit on a mount
    /// that never answers, and a row acting on a folder gone since fails as on any other.
    pub(crate) fn subject_folder(&self) -> Option<(PathBuf, String)> {
        self.folder_at(&self.subject_node()?)
    }

    /// A plain folder's node does, but not a Favorites row, which links to its folder.
    pub(crate) fn node_renames(&self, path: &[usize]) -> bool {
        !foldertree::is_favorite(&self.tree, path) && self.folder_at(path).is_some()
    }

    /// The folder and label of the node at `path` when it is a plain folder: not a drive, an
    /// unmounted drive nor another mount point.
    pub(crate) fn folder_at(&self, path: &[usize]) -> Option<(PathBuf, String)> {
        let node = self.tree.node(path)?;
        let place = foldertree::place_of(&self.tree, &self.tree_places, path)?;
        match &place {
            Place::Folder(dir) if self.unmounted_at(&place).is_none() && !self.is_mount(&place) => {
                Some((dir.clone(), node.label.clone()))
            }
            _ => None,
        }
    }

    /// By the tree's last read, which knows a folder reached through a link too, and by the mount
    /// table, which knows what was mounted since. Never asked of the folder: it may not answer.
    pub(crate) fn is_mount(&self, place: &Place) -> bool {
        let Place::Folder(dir) = place else {
            return false;
        };
        self.drive_mounts.contains(dir)
            || self.tree_places.is_mount(place)
            || reprisefs::ops::mount_points().contains(dir)
    }

    pub fn tree_path_of(&self, place: &Place) -> Option<Vec<usize>> {
        foldertree::path_of(&self.tree, &self.tree_places, place, &self.drive_mounts)
    }

    /// Off the loop, as [`Explorer::fill_node`] reads: [`Explorer::tree_follow`] only fills a node
    /// whose children are still empty. A read still in flight may predate the change, so its node
    /// is read again once it lands.
    pub fn refill_tree_node(&mut self, place: &Place, ctx: &mut Ctx) {
        if !self.views() {
            return;
        }
        for node in foldertree::refilled(&self.tree, &self.tree_places, place) {
            // Filling one node can drop another ([`Explorer::refollow`]).
            let Some(path) = self.node_path(&node) else {
                continue;
            };
            if let Some(f) = self.filling.iter_mut().find(|f| f.node == node) {
                f.again = true;
                continue;
            }
            self.fill_node(path, ctx);
        }
    }

    /// The children that wear their own icons come again, at the scale drawn now.
    pub(crate) fn refill_tree_art(&mut self, ctx: &mut Ctx) {
        for place in std::mem::take(&mut self.tree_art) {
            self.refill_tree_node(&place, ctx);
        }
    }

    fn note_art(&mut self, place: &Place, art: bool) {
        self.tree_art.retain(|p| p != place);
        if art {
            self.tree_art.push(place.clone());
        }
    }

    /// The unread nodes on the way have one [`LIST_WAIT`] together. The one it ends on fills on a
    /// later wake, and the tree follows then ([`Explorer::chasing`]).
    pub fn tree_follow(&mut self, place: &Place, ctx: &mut Ctx) {
        let until = Instant::now() + self.list_wait();
        // A node read within the wait fills here and the walk goes on, each node once.
        let mut tried = Vec::new();
        while let Some(path) = self.walk_to(place, ctx) {
            let Some(node) = self.node_at(&path).filter(|n| !tried.contains(n)) else {
                break;
            };
            tried.push(node.clone());
            let job = if self.filling.iter().any(|f| f.node == node) {
                None
            } else {
                let job = self.spawn_read(ctx, self.kids_reader(&path, node.0.clone()));
                match job.wait(until.saturating_duration_since(Instant::now())) {
                    Some(kids) => match self.fill_read(&node, kids, ctx) {
                        Some(_) => continue,
                        None => break,
                    },
                    None => Some(job),
                }
            };
            self.chasing = Some((place.clone(), Some(node.0.clone())));
            self.filling.extend(job.map(|job| Fill { node, job, again: false }));
            break;
        }
        self.chase(place, ctx);
    }

    /// The path of the node the walk stopped at unread.
    fn walk_to(&mut self, place: &Place, ctx: &mut Ctx) -> Option<Vec<usize>> {
        let (filled, unread) = self.keep_view(true, ctx, |ex, ctx| {
            let (tree, places, icons) = (&mut ex.tree, &mut ex.tree_places, &mut ctx.icons);
            foldertree::follow_read(tree, places, place, &ex.drive_mounts, icons, Vec::new())
        });
        for (p, art) in filled {
            self.note_art(&p, art);
        }
        if *place == self.place && self.mount_listed() {
            self.refollow = false;
        }
        unread
    }

    /// The walk stopped short at a folder read before the next one on the way was made, or before a
    /// write into its zip spelled that one another way: it is read again, and the tree follows.
    fn chase(&mut self, place: &Place, ctx: &mut Ctx) {
        if self.chasing.as_ref().is_some_and(|(t, _)| t == place) {
            return;
        }
        self.chasing = None;
        if self.tree_path_of(place).is_some() {
            return;
        }
        let chain = foldertree::chain(&self.tree, place, &self.drive_mounts);
        let Some(k) = chain.iter().rposition(|p| self.tree_path_of(p).is_some()) else {
            return;
        };
        let next = match chain.get(k + 1) {
            Some(Place::Folder(next)) => next.file_name(),
            Some(Place::Archive(file, inner)) => inner.file_name().or(file.file_name()),
            _ => return,
        };
        let dotted = next.is_some_and(|n| n.as_encoded_bytes().starts_with(b"."));
        if dotted && !self.folders.show_hidden {
            return;
        }
        let Some(short) = (self.tree_path_of(&chain[k])).and_then(|p| self.place_of(&p)) else {
            return;
        };
        self.chasing = Some((place.clone(), Some(short.clone())));
        self.refill_tree_node(&short, ctx);
    }

    fn mount_listed(&self) -> bool {
        // The chain runs Desktop, Computer, then the mount.
        let chain = self.place.chain_in(&self.drive_mounts);
        chain.get(2).is_some_and(|m| self.tree_path_of(m).is_some())
    }

    pub(crate) fn tree_layout(&self, ctx: &Ctx) -> Option<treeview::Layout> {
        let frame = self.layout(ctx).tree?;
        let px = ctx.theme.fonts.size_px;
        Some(treeview::layout(&self.tree, &ctx.text, px, frame, &ctx.theme.controls()))
    }

    /// Runs `change`, which may give the tree other rows or a sideways bar. The first row shown
    /// stays first; a new pick comes into view, and with `hold` one that was in view stays there.
    fn keep_view<T>(
        &mut self,
        hold: bool,
        ctx: &mut Ctx,
        change: impl FnOnce(&mut Self, &mut Ctx) -> T,
    ) -> T {
        // By id, as a path changes when a folder appears above it. A gap row has none.
        let ids = |tree: &TreeView| -> Vec<Option<u64>> {
            tree.visible().iter().map(|r| tree.node(&r.path).map(|n| n.id)).collect()
        };
        let pick = |tree: &TreeView| tree.node(tree.selected.as_ref()?).map(|n| n.id);
        let (rows, top, picked) = (ids(&self.tree), self.tree.top, pick(&self.tree));
        let first = rows.iter().skip(top).enumerate().find_map(|(k, id)| Some((k, (*id)?)));
        let held = hold
            && picked.is_some()
            && (self.tree_layout(ctx))
                .is_some_and(|tl| rows.iter().skip(top).take(tl.rows).any(|id| *id == picked));

        let done = change(self, ctx);

        let rows = ids(&self.tree);
        let row = |id: Option<u64>| rows.iter().position(|r| *r == id);
        if let Some((k, at)) = first.and_then(|(k, id)| Some((k, row(Some(id))?))) {
            self.tree.lift(at - k);
        }
        if let Some(tl) = self.tree_layout(ctx) {
            if pick(&self.tree) != picked {
                self.tree.follow(&tl);
            } else if let Some(i) = row(picked).filter(|_| held) {
                self.tree.select(i, &tl);
            }
            self.tree.clamp_top(&tl);
        }
        done
    }

    pub(crate) fn tree_into_view(&mut self, ctx: &Ctx) {
        if let Some(tl) = self.tree_layout(ctx) {
            self.tree.follow(&tl);
        }
    }
}
