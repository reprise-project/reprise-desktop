use crate::fileops::PasteTo;
use crate::foldertree::{self, Fill, Inputs, Kids};
use crate::menus;
use crate::place::Place;
use crate::sortphotos::Photos;
use crate::window::Popup;
use crate::{Explorer, Follow, LIST_WAIT, TREE_WAIT};
use repriseapp::iconjobs::IconWaits;
use repriseapp::listjob::Job;
use repriseapp::{Ctx, Reply};
use reprisefs::itemmenu::Verb;
use reprisefs::ops::DropOp;
use reprisefs::pins::Target;
use reprisefs::sendto::SendTo;
use reprisefs::subfolderwatch::SubfolderWatch;
use reprisekit::controls::treeview::{self, TreeView};
use std::path::{Path, PathBuf};

/// What a Folders tree menu opened without waiting on ([`Explorer::open_node_menu`]).
pub(crate) struct NodeMenuReads {
    /// The read naming the zip of the node's folder, until it lands.
    zip: Option<Job<Option<reprisefs::compress::Compress>>>,
    /// The zip's name Compress to shows, once read.
    compress: Option<String>,
}

impl Explorer {
    /// The Folders tree, or under a look whose frame runs down under the client the navigation
    /// pane ([`foldertree::build_nav`]).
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
                &world.inputs(),
                art,
                &world.specials,
            );
            return;
        }
        self.tree = TreeView::new(Vec::new(), treeview::Style::Explorer);
        foldertree::build(&mut self.tree, &mut self.tree_places, &mut ctx.icons);
        self.fill_node(vec![0], ctx);
    }

    /// The bookmarks changed: the navigation pane's Favorites lists them again
    /// ([`foldertree::refill_favorites`]). A selection on a row that went follows the place shown,
    /// and a pane scrolled past the Favorites keeps its rows in view.
    pub(crate) fn refill_favorites(&mut self, ctx: &mut Ctx) {
        if self.tree.style != treeview::Style::Nav {
            return;
        }
        let on_a_row = (self.tree.selected.as_ref()).is_some_and(|s| s.len() > 1 && s[0] == 0);
        let rows = |tree: &TreeView| {
            (tree.node(&[0])).map_or(0, |n| n.children.len() * n.expanded as usize)
        };
        let before = rows(&self.tree);
        let (favorites, _) = self.nav_places();
        let world = self.tree_world();
        foldertree::refill_favorites(
            &mut self.tree,
            &mut self.tree_places,
            &mut ctx.icons,
            favorites,
            &world.inputs(),
            (world.px, world.scale),
            &world.specials,
        );
        // `top`, `hot`, `over` and `drop_hilight` count visible rows, which the Favorites lead.
        if self.tree.top > before {
            self.tree.top = (self.tree.top + rows(&self.tree)).saturating_sub(before);
        }
        if let Some(tl) = self.tree_layout(ctx) {
            self.tree.clamp_top(&tl);
        }
        (self.tree.hot, self.tree.drop_hilight, self.tree.over.row) = (None, None, None);
        if on_a_row && self.tree.selected.as_deref() == Some(&[0]) {
            let place = self.place.clone();
            self.tree_follow(&place, ctx);
        }
    }

    /// The navigation pane's Favorites (the Desktop, the Downloads folder, then each bookmarked
    /// folder not already there) and its groups (Home, Computer, Network, the Recycle Bin), named.
    /// A bookmark's folder is listed whether or not it is there: nothing here stats a mount.
    pub(crate) fn nav_places(&self) -> (foldertree::Named, foldertree::Named) {
        let named = |p: Place| (self.title_of(&p), p);
        let downloads = crate::place::user_dirs()
            .dir("DOWNLOAD", "Downloads")
            .map(|d| Place::from_path(&d));
        let mut favorites: foldertree::Named = [Some(Place::Desktop), downloads]
            .into_iter()
            .flatten()
            .map(named)
            .collect();
        for f in self.favorites().iter() {
            if f.target.is_place() {
                let p = Place::of_target(&f.target, &self.shares.shares);
                if !favorites.iter().any(|(_, q)| *q == p) {
                    favorites.push((reprisefs::pins::shown_name(&f.target, &f.label), p));
                }
            }
        }
        let groups = [
            Place::Home,
            Place::Computer,
            Place::network(),
            Place::RecycleBin,
        ];
        (favorites, groups.into_iter().map(named).collect())
    }

    /// Folder `from` is at `to` now: a node read in flight for a place under it would land on no
    /// node, so the node standing for the new place is read again. The Documents node stays
    /// ([`foldertree::follow_rename`]), and so does its read.
    pub(crate) fn fills_follow_rename(&mut self, from: &Path, to: &Path, ctx: &mut Ctx) {
        let mut moved = Vec::new();
        self.filling.retain(|f| match f.place.renamed(from, to) {
            _ if f.place == Place::Documents => true,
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
        let Some(place) = self.place_of(&path) else {
            return;
        };
        if self.filling.iter().any(|f| f.is(&place, &path)) {
            return;
        }
        let read = self.kids_reader(&path, place.clone());
        self.fill_from(place, path, read, ctx);
    }

    fn fill_from(
        &mut self,
        place: Place,
        at: Vec<usize>,
        read: impl FnOnce() -> Kids + Send + 'static,
        ctx: &mut Ctx,
    ) {
        match self.read_job(ctx, read) {
            Ok(kids) => {
                self.fill_read(&place, &at, kids, ctx);
                self.chase_landed(&place, ctx);
            }
            Err(job) => self.filling.push(Fill::new(place, at, job)),
        }
    }

    /// Hidden Items flipped: every Folders node holding children is read again, parents first, so
    /// what is open stays open, hidden folders come or go, and each child's + is worked out again.
    pub fn rescan_tree(&mut self, ctx: &mut Ctx) {
        for (at, place) in foldertree::filled(&self.tree, &self.tree_places) {
            // A parent read first may have moved or dropped the node.
            let Some(at) = foldertree::landing(&self.tree, &self.tree_places, &place, &at) else {
                continue;
            };
            if let Some(f) = self.filling.iter_mut().find(|f| f.is(&place, &at)) {
                f.again = true;
                continue;
            }
            let world = self.tree_world();
            let of = place.clone();
            let read = move || {
                foldertree::read_kids(
                    &of,
                    &world.inputs(),
                    &[],
                    (world.px, world.scale),
                    &world.specials,
                )
            };
            self.fill_from(place, at, read, ctx);
        }
    }

    /// How long the loop waits on a listing: [`LIST_WAIT`], or not at all while a test holds reads.
    pub(crate) fn list_wait(&self) -> std::time::Duration {
        #[cfg(test)]
        {
            self.waits.set(self.waits.get() + 1);
            if self.held.is_some() || self.held_listings.is_some() {
                return std::time::Duration::ZERO;
            }
        }
        LIST_WAIT
    }

    /// How long a listing waits on each Folders node on its way: [`TREE_WAIT`], or not at all while
    /// a test holds those reads.
    pub(crate) fn tree_wait(&self) -> std::time::Duration {
        #[cfg(test)]
        if self.held_trees.is_some() {
            return std::time::Duration::ZERO;
        }
        TREE_WAIT
    }

    /// Runs `read` on a listing thread and waits [`LIST_WAIT`] for it; a later answer (a dead
    /// mount) comes back as the job, for a wake to take.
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

    /// Runs `read` on a listing thread that wakes the window once it answers. While a test holds
    /// reads, it waits for the test's write lock to drop first.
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

    /// The read of the children of the node at `path`, standing for `place`, for a thread.
    pub(crate) fn kids_reader(
        &self,
        path: &[usize],
        place: Place,
    ) -> impl FnOnce() -> Kids + Send + 'static {
        self.kids_reader_in(&self.tree, &self.tree_places, path, place)
    }

    /// [`Explorer::kids_reader`] for a node of another tree over this window's places (the
    /// Move/Copy picker's).
    pub(crate) fn kids_reader_in(
        &self,
        tree: &TreeView,
        places: &foldertree::Places,
        path: &[usize],
        place: Place,
    ) -> impl FnOnce() -> Kids + Send + 'static {
        let held: Vec<(Place, foldertree::Held)> = tree
            .node(path)
            .map(|n| {
                foldertree::held_children(n, places)
                    .map(|(p, h)| (p.clone(), h))
                    .collect()
            })
            .unwrap_or_default();
        let world = foldertree::World {
            targets_only: places.targets_only,
            ..self.tree_world()
        };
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
    /// [`foldertree::follow_with`].
    pub(crate) fn chain_reader(
        &self,
        places: &foldertree::Places,
        chain: Vec<Place>,
    ) -> impl FnOnce() -> foldertree::Chain + Send + 'static {
        let world = foldertree::World {
            targets_only: places.targets_only,
            ..self.tree_world()
        };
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

    /// Fills the node a read of `place` begun at `at` lands on ([`foldertree::landing`]) from
    /// `kids`, and gives its path. A filled Computer that now holds the mount the place is on takes
    /// the tree there ([`Explorer::refollow`]).
    fn fill_read(
        &mut self,
        place: &Place,
        at: &[usize],
        kids: Kids,
        ctx: &mut Ctx,
    ) -> Option<Vec<usize>> {
        let path = foldertree::landing(&self.tree, &self.tree_places, place, at)?;
        let inp = Inputs {
            show_hidden: self.folders.show_hidden,
            drives: &self.drives,
            volumes: &self.volumes,
            shares: &self.shares.shares,
            drive_mounts: &self.drive_mounts,
            portable: &self.portable,
            archives: Some(foldertree::Archives {
                globs: &self.globs,
                listings: &self.archives,
            }),
        };
        let art = foldertree::fill_with(
            &mut self.tree,
            &mut self.tree_places,
            path.clone(),
            kids,
            &inp,
            &mut ctx.icons,
        );
        self.note_art(place, art);
        if let Some(tl) = self.tree_layout(ctx) {
            self.tree.clamp_top(&tl);
        }
        if self.refollow && *place == Place::Computer && self.mount_listed() {
            self.refollow = false;
            let here = self.place.clone();
            self.tree_follow(&here, ctx);
        }
        Some(path)
    }

    /// The node a chase read again ([`Explorer::chasing`]) is filled: the tree follows the place
    /// it chases, once.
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

    /// Fills the nodes whose late reads ([`Explorer::fill_node`]) answered: true when one did.
    pub(crate) fn take_fills(&mut self, ctx: &mut Ctx) -> bool {
        let mut done = Vec::new();
        self.filling.retain(|f| match f.job.take() {
            Some(kids) => {
                done.push((f.place.clone(), f.at.clone(), kids, f.again));
                false
            }
            None => true,
        });
        let filled = !done.is_empty();
        for (place, at, kids, again) in done {
            let landed = self.fill_read(&place, &at, kids, ctx);
            match (again, landed) {
                (true, Some(path)) => self.fill_node(path, ctx),
                (true, None) => {}
                (false, _) => self.chase_landed(&place, ctx),
            }
        }
        filled
    }

    /// Points the tree's watch at the folders of its expanded nodes, so a subfolder or compressed
    /// folder made or removed outside the window refills their nodes on a wake. A closed window
    /// watches none.
    pub(crate) fn sync_tree_watch(&mut self, ctx: &Ctx) {
        if self.closing {
            return;
        }
        let dirs = foldertree::expanded_dirs(&self.tree, &self.tree_places);
        if dirs == self.tree_watched {
            return;
        }
        if self.tree_watch.is_none() && !dirs.is_empty() {
            let wake = ctx.wake.clone();
            let globs = self.globs.clone();
            let zips = move |name: &std::ffi::OsStr| foldertree::compressed_name(&globs, name);
            match SubfolderWatch::new(zips, move || wake.wake()) {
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

    /// The folder the tree menu's Pin to Places acts on for the selected node.
    pub fn node_pin_dir(&self) -> Option<Target> {
        self.pin_dir_of(&self.place_of(self.tree.selected.as_ref()?)?)
    }

    /// [`Explorer::node_pin_dir`] for the noted node ([`Explorer::note_node_subject`]).
    pub(crate) fn subject_pin_dir(&self) -> Option<Target> {
        self.pin_dir_of(&self.node_subject.as_ref()?.0)
    }

    /// Any node's folder but Computer's, the Recycle Bin's and an unmounted drive's, which are not
    /// folders.
    fn pin_dir_of(&self, place: &Place) -> Option<Target> {
        match place {
            Place::Computer | Place::RecycleBin => None,
            // A pinned share that is not connected.
            Place::Network(uri) => Some(Target::Uri(uri.clone())).filter(Target::is_place),
            place if self.unmounted_at(place).is_some() => None,
            place => place.path().map(Target::of),
        }
    }

    /// Opens the right-click menu of the selected node of the Folders tree at `at`, without
    /// waiting: the zip its Compress to row names and the Send To drives are read on threads,
    /// and the menu is built again where it stands as they land
    /// ([`Explorer::take_node_menu_reads`]).
    pub(crate) fn open_node_menu(
        &mut self,
        at: (i32, i32),
        by_keyboard: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let zip = self.node_folder().map(|(dir, _)| {
            let paths = vec![dir];
            self.spawn_read(ctx, move || crate::extracting::zip_target(&paths))
        });
        self.node_reads = Some(NodeMenuReads {
            zip,
            compress: None,
        });
        let (menu, waits) = self.node_menu(ctx);
        self.popup = Some(Popup::new(at, menu, ctx, by_keyboard).waiting(waits));
        if let Some(p) = self.popup.as_mut() {
            p.node = true;
        }
        Reply::redraw()
    }

    /// A wake while the tree menu is up: a read it waits on that landed puts its rows in the
    /// open menu, which keeps its submenu and lit row ([`crate::window::Popup::retree`]). The
    /// menu stays as it is once its node is gone.
    pub(crate) fn take_node_menu_reads(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        if !self.popup.as_ref().is_some_and(|p| p.node) {
            self.node_reads = None;
            return None;
        }
        let r = self.node_reads.as_mut()?;
        if let Some(c) = r.zip.as_ref().and_then(Job::take) {
            r.zip = None;
            r.compress = c.and_then(|c| Some(c.zip.file_name()?.to_string_lossy().into_owned()));
        }
        let path = self.subject_node()?;
        let (menu, waits) = self.build_node_menu(&path, ctx);
        let popup = self.popup.as_mut()?;
        if *popup.menu() == menu {
            return None;
        }
        popup.retree(menu, waits, ctx);
        Some(Reply::redraw())
    }

    /// The right-click menu of the selected node of the Folders tree, and the Send To icons it
    /// waits on: a plain folder's carries the file list's rows for it ([`menus::tree_folder_menu`]).
    /// Its reads start here; the menu holds what landed so far.
    pub fn node_menu(&mut self, ctx: &mut Ctx) -> (crate::commands::Menu, IconWaits) {
        self.note_node_subject();
        self.start_send_reads(ctx);
        let path = self.tree.selected.clone().unwrap_or_default();
        self.build_node_menu(&path, ctx)
    }

    /// The menu of the node at `path`.
    fn build_node_menu(
        &mut self,
        path: &[usize],
        ctx: &mut Ctx,
    ) -> (crate::commands::Menu, IconWaits) {
        let (expanded, has_children) =
            (self.tree.node(path)).map_or((false, false), |n| (n.expanded, n.has_children));
        let place = self.place_of(path);
        let pinned = (place.as_ref().and_then(|p| self.pin_dir_of(p)))
            .map(|dir| reprisefs::pins::is_pinned(&self.pinned(), &dir));
        let mut waits = IconWaits::default();
        if self.folder_at(path).is_none() {
            let drive = place.as_ref().and_then(|p| self.drive_node(p));
            let sheet = drive.is_some() || place == Some(Place::RecycleBin);
            let rows = drive.unwrap_or_default();
            let menu = menus::tree_menu(expanded, has_children, sheet, pinned, rows);
            return (menu, waits);
        }
        let send_to = self.build_node_send_to(&mut waits, ctx);
        let pictures = |place| crate::pane::is_pictures(&self.roots, place);
        let state = menus::MenuState {
            selection: 1,
            sort_photos: place.as_ref().is_some_and(pictures),
            can_paste: repriseapp::clipboard_has_files(),
            can_paste_image: repriseapp::clipboard_has_image(),
            pinned,
            compress: self.node_reads.as_ref().and_then(|r| r.compress.clone()),
            no_bsdtar: !reprisefs::archive::has_bsdtar(),
            local_paths: true,
            ..Default::default()
        };
        let renames = self.node_renames(path);
        let menu = menus::tree_folder_menu(expanded, has_children, renames, &state, &send_to);
        (menu, waits)
    }

    /// The rows of `place`'s node when it is one of Computer's drives or shares, as its row there
    /// has them: Disk Usage while it is mounted, Eject or Disconnect where it comes off.
    pub(crate) fn drive_node(&self, place: &Place) -> Option<menus::DriveRows> {
        let Place::Folder(at) = place else {
            return None;
        };
        let mounted = self.drive_mounts.contains(at);
        (mounted || self.unmounted_at(place).is_some()).then(|| menus::DriveRows {
            disk_usage: mounted,
            eject: self.leaves_as_share(at),
        })
    }

    /// Properties on a drive's node: the sheet its row in Computer opens. None for another node.
    pub(crate) fn node_drive_properties(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let (place, _) = self.node_subject.clone()?;
        self.drive_node(&place)?;
        if let Some(crate::Unmounted::Volume(v)) = self.unmounted_at(&place) {
            return Some(self.open_volume_properties(*v, ctx));
        }
        let name = self.tree.node(&self.subject_node()?)?.label.clone();
        Some(self.open_properties(&place.path()?, &name, &name, ctx))
    }

    /// The tree menu's [`crate::commands::Command::Node`] row `verb` on the node's folder or drive.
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
            Verb::SortPhotos => self.begin_sort_photos(Some(Photos::In(dir)), ctx),
            Verb::Compress => self.zip_paths(vec![dir], ctx),
            Verb::Paste => {
                self.menu_paste = Some(PasteTo::Folder(dir));
                self.begin_paste_on_item()
            }
            Verb::CopyAsPath => Reply {
                copy: Some(reprisefs::ops::shell_paths([dir.as_path()])),
                ..Reply::none()
            },
            Verb::CreateShortcut => match dir.parent().map(Path::to_path_buf) {
                Some(parent) => {
                    let shortcut = |_: &Path| Some(DropOp::Shortcut);
                    self.put_all(&[dir], &parent, &shortcut, false, ctx)
                }
                None => Reply::none(),
            },
            _ => Reply::none(),
        }
    }

    /// The tree folder menu's Send To row `i` on the node's folder.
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
        self.node_subject = selected.and_then(|p| Some((self.place_of(p)?, p.clone())));
        self.node_volume = (self.node_subject.as_ref())
            .and_then(|(place, _)| place.path())
            .and_then(|at| self.volume_at(&at).cloned());
    }

    /// The node noted ([`Explorer::note_node_subject`]): the one at the noted path while it still
    /// stands for the noted place, else the selected one while it does, else the one for it
    /// nearest the noted path ([`foldertree::landing`]).
    pub(crate) fn subject_node(&self) -> Option<Vec<usize>> {
        let (subject, at) = self.node_subject.as_ref()?;
        let stands = |p: &&Vec<usize>| self.place_of(p).as_ref() == Some(subject);
        match Some(at)
            .filter(stands)
            .or(self.tree.selected.as_ref().filter(stands))
        {
            Some(path) => Some(path.clone()),
            None => foldertree::landing(&self.tree, &self.tree_places, subject, at),
        }
    }

    /// [`Explorer::folder_at`] the noted node. Its folder is not looked at: it may sit on a mount
    /// that never answers, and a row acting on a folder gone since fails as on any other.
    pub(crate) fn subject_folder(&self) -> Option<(PathBuf, String)> {
        self.folder_at(&self.subject_node()?)
    }

    /// [`Explorer::folder_at`] the selected node.
    pub fn node_folder(&self) -> Option<(PathBuf, String)> {
        self.folder_at(self.tree.selected.as_ref()?)
    }

    /// Whether the node at `path` renames in place: a plain folder's, but not a Favorites row of
    /// the navigation pane, which links to its folder.
    pub(crate) fn node_renames(&self, path: &[usize]) -> bool {
        let favorite = self.tree.style == treeview::Style::Nav && path.len() > 1 && path[0] == 0;
        !favorite && self.folder_at(path).is_some()
    }

    /// The folder and label of the node at `path` when it is a plain folder: not a drive, an
    /// unmounted drive nor another mount point. Asked of the tree alone, never of the folder.
    pub(crate) fn folder_at(&self, path: &[usize]) -> Option<(PathBuf, String)> {
        let node = self.tree.node(path)?;
        let place = foldertree::place_of(&self.tree, &self.tree_places, path)?;
        match &place {
            Place::Folder(dir)
                if self.unmounted_at(&place).is_none()
                    && !self.drive_mounts.contains(dir)
                    && !self.tree_places.is_mount(&place) =>
            {
                Some((dir.clone(), node.label.clone()))
            }
            _ => None,
        }
    }

    pub fn tree_path_of(&self, place: &Place) -> Option<Vec<usize>> {
        foldertree::path_of(&self.tree, &self.tree_places, place, &self.drive_mounts)
    }

    /// Reads the children of the nodes [`foldertree::refill_paths`] gives for `place` again, off
    /// the loop as [`Explorer::fill_node`] reads: [`Explorer::tree_follow`] only fills a node whose
    /// children are still empty. A read of a node still in flight may predate the change, so that
    /// node is read again once it lands. A closed window reads none.
    pub fn refill_tree_node(&mut self, place: &Place, ctx: &mut Ctx) {
        if self.closing {
            return;
        }
        for (at, place) in foldertree::refill_paths(&self.tree, &self.tree_places, place) {
            // Filling one node can move another ([`Explorer::refollow`]).
            let Some(path) = foldertree::landing(&self.tree, &self.tree_places, &place, &at) else {
                continue;
            };
            if let Some(f) = self.filling.iter_mut().find(|f| f.is(&place, &path)) {
                f.again = true;
                continue;
            }
            self.fill_node(path, ctx);
        }
    }

    /// Reads the children of the nodes whose children wear their own icons again
    /// ([`Explorer::refill_tree_node`]), so those come at the scale drawn now.
    pub(crate) fn refill_tree_art(&mut self, ctx: &mut Ctx) {
        for place in std::mem::take(&mut self.tree_art) {
            self.refill_tree_node(&place, ctx);
        }
    }

    /// Notes whether a fill of `place`'s node left a child wearing its own icon.
    fn note_art(&mut self, place: &Place, art: bool) {
        self.tree_art.retain(|p| p != place);
        if art {
            self.tree_art.push(place.clone());
        }
    }

    /// Walks the tree to `place`. A node on the way still unread is read on a listing thread
    /// within [`LIST_WAIT`]; past it the node fills on a later wake ([`Explorer::take_fills`]) and
    /// the tree follows once it lands ([`Explorer::chasing`]).
    pub fn tree_follow(&mut self, place: &Place, ctx: &mut Ctx) {
        self.tree_follow_with(place, Vec::new(), None, ctx);
    }

    /// [`Explorer::tree_follow`] with the children of the places on the way a listing read
    /// ([`foldertree::read_kids`]), and the read of the first one it did not wait for (`late`),
    /// which stands as that node's fill.
    pub(crate) fn tree_follow_with(
        &mut self,
        place: &Place,
        mut read: Vec<(Place, Kids)>,
        late: Option<(Place, Job<Kids>)>,
        ctx: &mut Ctx,
    ) {
        let mut late = late.filter(|(p, _)| !self.filling.iter().any(|f| f.place == *p));
        if let Some(kids) = late.as_ref().and_then(|(_, job)| job.take()) {
            read.extend(late.take().map(|(p, _)| (p, kids)));
        }
        // A listing that read a node itself makes the fills listings started for it moot.
        (self.filling).retain(|f| !(f.listing && read.iter().any(|(p, _)| *p == f.place)));
        // A node read within the wait fills here and the walk goes on, each node once.
        let mut tried = Vec::new();
        while let Some(path) = self.walk_to(place, std::mem::take(&mut read), ctx) {
            let Some(at) = self.place_of(&path).filter(|_| !tried.contains(&path)) else {
                break;
            };
            tried.push(path.clone());
            let late = late.take().filter(|(p, _)| *p == at);
            let job = if self.filling.iter().any(|f| f.is(&at, &path)) {
                None
            } else if let Some((_, job)) = late {
                Some(job)
            } else {
                match self.read_job(ctx, self.kids_reader(&path, at.clone())) {
                    Ok(kids) => match self.fill_read(&at, &path, kids, ctx) {
                        Some(_) => continue,
                        None => break,
                    },
                    Err(job) => Some(job),
                }
            };
            self.chasing = Some((place.clone(), Some(at.clone())));
            self.filling.extend(job.map(|job| Fill::new(at, path, job)));
            break;
        }
        self.chase(place, ctx);
    }

    /// One walk of [`foldertree::follow_read`] to `place`: the path of the node it stopped at
    /// unread.
    fn walk_to(
        &mut self,
        place: &Place,
        read: Vec<(Place, Kids)>,
        ctx: &mut Ctx,
    ) -> Option<Vec<usize>> {
        let inp = Inputs {
            show_hidden: self.folders.show_hidden,
            drives: &self.drives,
            volumes: &self.volumes,
            shares: &self.shares.shares,
            drive_mounts: &self.drive_mounts,
            portable: &self.portable,
            archives: Some(foldertree::Archives {
                globs: &self.globs,
                listings: &self.archives,
            }),
        };
        let (tree, places, icons) = (&mut self.tree, &mut self.tree_places, &mut ctx.icons);
        let (filled, unread) = foldertree::follow_read(tree, places, place, &inp, icons, read);
        for (p, art) in filled {
            self.note_art(&p, art);
        }
        if let Some(tl) = self.tree_layout(ctx) {
            self.tree.follow(&tl);
        }
        if *place == self.place && self.mount_listed() {
            self.refollow = false;
        }
        unread
    }

    /// The walk to `place` stopped short at a folder read before the next one on the way was
    /// made: that folder is read again, and the tree follows once it lands ([`Explorer::chasing`]).
    /// A place the tree never holds is not chased: one whose next folder is hidden with Hidden
    /// Items off, one that is no folder (a server), or one off every node the tree holds.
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
        let Some(Place::Folder(next)) = chain.get(k + 1) else {
            return;
        };
        let dotted = (next.file_name()).is_some_and(|n| n.as_encoded_bytes().starts_with(b"."));
        if dotted && !self.folders.show_hidden {
            return;
        }
        let Some(short) = (self.tree_path_of(&chain[k])).and_then(|p| self.place_of(&p)) else {
            return;
        };
        self.chasing = Some((place.clone(), Some(short.clone())));
        self.refill_tree_node(&short, ctx);
    }

    /// Whether the Folders tree holds the mount the place is on.
    fn mount_listed(&self) -> bool {
        // The chain runs Desktop, Computer, then the mount.
        let chain = self.place.chain_in(&self.drive_mounts);
        chain.get(2).is_some_and(|m| self.tree_path_of(m).is_some())
    }

    /// The Folders pane's layout, while it is shown.
    pub(crate) fn tree_layout(&self, ctx: &Ctx) -> Option<treeview::Layout> {
        let frame = self.layout(ctx).tree?;
        let px = ctx.theme.fonts.size_px;
        Some(treeview::layout(
            &self.tree,
            &ctx.text,
            px,
            frame,
            &ctx.theme.controls(),
        ))
    }

    /// Scrolls the Folders pane to the shown place's node, as a pane just turned on opens.
    pub(crate) fn tree_into_view(&mut self, ctx: &Ctx) {
        if let Some(tl) = self.tree_layout(ctx) {
            self.tree.follow(&tl);
        }
    }
}
