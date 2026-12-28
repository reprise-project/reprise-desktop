//! Going to a place, reading it off the loop and putting its items in the window.

use crate::cli::{Alone, Start};
use crate::place::{Found, Listed, Place, archive_place, list};
use crate::{
    AfterRead, Checking, Explorer, Focus, Follow, NoteAct, Read, Reading, Since, Unmounted,
    departures, mediaprobe, pane, place, search, zipkey,
};
use repriseapp::listicons::ReadIcons;
use repriseapp::listjob::Job;
use repriseapp::{Ctx, Reply};
use reprisefs::folderwatch::Seen;
use reprisefs::listing::Item;
use reprisefs::program::Confirm;
use reprisekit::controls::shellview::{self, Entry, Group};
use reprisekit::history::History;
use reprisekit::icontheme::ListingIcons;
use reprisekit::tr;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn past(at: &mut Instant) -> bool {
    *at <= Instant::now()
}

impl Explorer {
    /// Go somewhere new, recorded in the history. Going where we already are
    /// is a refresh: Enter on unchanged address text re-lists the folder. A search under way
    /// or shown there ends instead, back to the folder's listing. An unmounted drive's device
    /// or phone's address (its Folders node) mounts, then shows.
    pub fn go(&mut self, place: Place, ctx: &mut Ctx) -> Reply {
        match self.unmounted_at(&place) {
            Some(Unmounted::Volume(v)) => return self.mount_and_open(*v, ctx),
            Some(Unmounted::Device(d)) => return self.mount_device_and_open(d, ctx),
            None => {}
        }
        if let Place::Device { uri, .. } = &place {
            // Mounted since its node was listed, or unplugged: then its node goes, and the tree
            // picks the place the view shows again.
            return match self.device(uri).and_then(|d| d.mount) {
                Some(at) => self.go(Place::Folder(at), ctx),
                None => {
                    let here = self.place.clone();
                    self.tree_follow(&here, ctx);
                    self.refill_tree_node(&Place::Computer, ctx);
                    Reply::redraw()
                }
            };
        }
        if let Place::Network(uri) = &place
            && self.awaits_server(&place)
        {
            // A share or server pinned or among the Favorites.
            return match reprisefs::netshare::folder_of(uri, &self.shares.shares) {
                Some(at) => self.go(Place::Folder(at), ctx),
                None => self.connect_to(uri, ctx),
            };
        }
        self.arrive(place, ctx)
    }

    /// Whether going to `place` connects first: a share by its address, or a server whose shares
    /// the window neither shows nor reads.
    pub(crate) fn awaits_server(&self, place: &Place) -> bool {
        let shown = *place == self.place && self.unread.is_none();
        let read = self.reading.as_ref().is_some_and(|r| r.key.0 == *place);
        place.connects() || place.is_server() && !shown && !read
    }

    /// [`Explorer::go`] to a place that can be listed, as a server just connected.
    pub(crate) fn arrive(&mut self, place: Place, ctx: &mut Ctx) -> Reply {
        if place == self.place {
            // Going where the window already is drops another place still being read.
            if let Some(r) = self.reading.take_if(|r| r.key.0 != place) {
                self.leave(r);
            }
            let ended = self.end_search(ctx).unwrap_or_default();
            return ended.and(self.refresh_asked(ctx));
        }
        self.history.visit(place.clone());
        self.show(place, ctx)
    }

    /// Goes to typed address text. Whether a typed folder exists is asked on a listing thread
    /// through `is_dir`, so one on a dead mount never hangs the loop; an answer later than
    /// [`repriseapp::listjob::WAIT`] lands on a wake ([`Explorer::take_checked`]).
    pub(crate) fn navigate(
        &mut self,
        text: &str,
        is_dir: impl FnOnce(&Path) -> bool + Send + 'static,
        ctx: &mut Ctx,
    ) -> Reply {
        let typed = match text == self.place.address_in(&self.shares.shares) {
            true => text,
            false => text.trim(),
        };
        self.checking = None;
        let Some((place, dir)) = Place::read_address(typed, Some(&self.place), &self.shares.shares)
        else {
            return self.not_found(typed, ctx);
        };
        let Some(dir) = dir else {
            return self.go(place, ctx);
        };
        let job = self.check_place(place.clone(), dir, is_dir, Place::Network, ctx);
        match job.wait(repriseapp::listjob::WAIT) {
            Some(found) => self.checked(Some(typed), place, found, ctx),
            None => {
                self.checking = Some(Checking {
                    typed: Some(typed.to_string()),
                    place,
                    from: self.place.clone(),
                    job,
                    tells: self.tells(ctx),
                });
                Reply::none()
            }
        }
    }

    /// Goes to a typed folder whose check ([`Explorer::navigate`]) answered late, unless the
    /// window has moved on since.
    pub(crate) fn take_checked(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let c = self.checking.as_mut()?;
        let Some(found) = c.job.take() else {
            c.tells.take_if(past)?;
            let place = c.place.clone();
            return Some(self.tell_silent(&self.title_of(&place), ctx));
        };
        let c = self.checking.take()?;
        (c.from == self.place).then(|| self.checked(c.typed.as_deref(), c.place, found, ctx))
    }

    fn checked(&mut self, typed: Option<&str>, place: Place, found: Found, ctx: &mut Ctx) -> Reply {
        match (typed, found) {
            (Some(_), Found::Place(found)) => self.go(found, ctx),
            (Some(typed), Found::File(it)) => self.open_typed(typed, *it, ctx),
            (Some(typed), _) => self.not_found(typed, ctx),
            (None, Found::Place(found)) if found == place => Reply::none(),
            (None, Found::Place(found)) if found.connects() => {
                self.history = History::new(Place::Computer);
                self.show(Place::Computer, ctx).and(self.go(found, ctx))
            }
            (None, Found::Place(found)) => {
                self.history = History::new(found.clone());
                self.show(found, ctx)
            }
            (None, found) => {
                self.history = History::new(Place::Home);
                let shown = self.show(Place::Home, ctx);
                // A start folder inside an archive says it is not there, as typing it would.
                match found {
                    Found::NotHeld(path) => shown.and(self.not_found(&path.to_string_lossy(), ctx)),
                    _ => shown,
                }
            }
        }
    }

    /// What the folder `dir` typed for `place` is, read on a listing thread. On a share that is not
    /// connected it is what `away` makes of the address.
    pub(crate) fn check_place(
        &mut self,
        place: Place,
        dir: PathBuf,
        is_dir: impl FnOnce(&Path) -> bool + Send + 'static,
        away: fn(String) -> Place,
        ctx: &Ctx,
    ) -> Job<Found> {
        // Only an archive on the path asks the programs, whether one opens it instead.
        let archived = (dir.ancestors().filter_map(|p| p.file_name())).any(|n| {
            (self.globs.mime_of_name(&n.to_string_lossy()))
                .is_some_and(|m| reprisefs::extract::is_archive(&m))
        });
        if archived {
            self.app_index.ready();
        }
        let (globs, apps) = (self.globs.clone(), self.app_index.clone());
        let archives = self.archives.clone();
        Job::spawn(Some(&ctx.wake), move || {
            if is_dir(&dir) {
                return Found::Place(place);
            }
            if let Some(uri) = reprisefs::netshare::not_connected(&dir) {
                return Found::Place(away(uri));
            }
            match archive_place(&dir, &globs, &apps, &archives) {
                Found::Missing if dir.is_file() => {
                    Found::File(Box::new(reprisefs::listing::item_at(&dir, &globs)))
                }
                found => found,
            }
        })
    }

    /// Opens the file `it` typed into the Address as `typed`, and the field names the place shown
    /// again unless it has been typed in since.
    fn open_typed(&mut self, typed: &str, it: Item, ctx: &mut Ctx) -> Reply {
        if self.address.text().trim() == typed {
            self.reset_address_here(ctx);
        }
        self.open_named(it, ctx)
    }

    /// The file `it` that an address names opens as a double click opens it.
    pub(crate) fn open_named(&mut self, it: Item, ctx: &mut Ctx) -> Reply {
        let how = Confirm::on_open(repriseconf::current().confirm_scripts);
        self.open_item(it, repriseconf::current().script_open, how, Follow::Here, ctx)
    }

    /// Opens the window built by `build` on the command line's [`Start`]. Its folder is checked
    /// on a listing thread beside the first listing, as typed text is ([`Explorer::navigate`]),
    /// so the window maps even when the folder sits on a dead mount; a missing folder opens Home.
    pub(crate) fn open(
        start: Start,
        is_dir: impl FnOnce(&Path) -> bool + Send + 'static,
        build: impl FnOnce(Place, &mut Ctx) -> Explorer,
        ctx: &mut Ctx,
    ) -> Explorer {
        let Start { place, dir, select, connect, alone, search, tabs } = start;
        let mut ex = build(place.clone(), ctx);
        // A restored window connects to nothing, as a log on could then ask for a password.
        let away: fn(String) -> Place = match &tabs {
            Some(_) => |_| Place::Computer,
            None => Place::Network,
        };
        let check = dir.map(|d| ex.check_place(place.clone(), d, is_dir, away, ctx));
        if let Some(tabs) = tabs {
            ex.restore_tabs(tabs, ctx);
        }
        ex.for_desktop = matches!(alone, Some(Alone::Delete { .. } | Alone::EmptyBin));
        if !select.is_empty() {
            ex.select_once_listed(place.clone(), select, Some(ex.touches), ctx);
        }
        if let Some(job) = check {
            // A listing still being read means the mount is slow: the check would be too.
            let found = match ex.reading {
                None => job.wait(repriseapp::listjob::WAIT),
                Some(_) => job.take(),
            };
            match found {
                Some(found) => {
                    let _ = ex.checked(None, place, found, ctx);
                }
                None => {
                    // The listing beside it tells.
                    let (from, tells) = (place.clone(), None);
                    ex.checking = Some(Checking { typed: None, place, from, job, tells })
                }
            }
        }
        if let Some(uri) = connect {
            let _ = ex.connect_to(&uri, ctx);
        }
        if let Some(text) = search {
            ex.opened_to_search = true;
            let _ = ex.search_focus();
            if !text.is_empty() {
                let _ = ex.navrow.search.key(reprisekit::textedit::EditKey::Insert(text));
                let _ = ex.run_search(ctx);
            }
        }
        ex
    }

    /// Up and Back: `place` shown by `show`, with the folder the window leaves selected there.
    pub(crate) fn return_to(
        &mut self,
        place: Place,
        ctx: &mut Ctx,
        show: impl FnOnce(&mut Self, Place, &mut Ctx) -> Reply,
    ) -> Reply {
        let left = match (&place, &self.place) {
            (Place::Desktop, _) => self.place.row_path().or_else(|| self.place.path()),
            (Place::Archive(up, _), Place::Archive(file, inner)) if up != file => {
                reprisefs::archivecopy::holder(file).map(|(outer, entry)| outer.join(entry))
            }
            (_, Place::Archive(file, inner)) => Some(place::in_archive(file, inner)),
            _ => self.place.path(),
        };
        let reply = show(self, place.clone(), ctx);
        if let Some(left) = left {
            self.select_once_listed(place, vec![left], Some(self.touches), ctx);
        }
        reply
    }

    /// The place the window is reading to show, else the one it shows.
    pub(crate) fn heading(&self) -> &Place {
        self.reading.as_ref().map_or(&self.place, |r| &r.key.0)
    }

    /// Selects `paths` in `place`, the first scrolled into view ([`Explorer::once_listed`]).
    pub(crate) fn select_once_listed(
        &mut self,
        place: Place,
        paths: Vec<PathBuf>,
        since: Since,
        ctx: &mut Ctx,
    ) {
        if self.late {
            return;
        }
        let _ = self.once_listed(place, AfterRead::Select(paths, since), ctx);
    }

    /// Runs `after` on `place`'s listing: now when it is the listing shown, else once the read
    /// of `place` under way lands. Dropped when the window is reading or showing another place.
    pub(crate) fn once_listed(&mut self, place: Place, after: AfterRead, ctx: &mut Ctx) -> Reply {
        match &mut self.reading {
            Some(r) if r.key.0 == place => {
                r.after.push(after);
                Reply::none()
            }
            None if place == self.place => self.run_after(vec![after], ctx),
            _ => Reply::none(),
        }
    }

    /// Runs what waited on the listing now shown ([`Reading::after`]).
    fn run_after(&mut self, after: Vec<AfterRead>, ctx: &mut Ctx) -> Reply {
        let mut reply = Reply::none();
        for a in after {
            reply = reply.and(match a {
                AfterRead::Select(_, since)
                | AfterRead::Made(_, _, since)
                | AfterRead::LeaveAddress(since)
                    if since != Some(self.touches) =>
                {
                    Reply::none()
                }
                AfterRead::Select(paths, _) => {
                    self.select_shown(&paths, ctx);
                    Reply::none()
                }
                AfterRead::Made(path, rename, _) => {
                    self.pick_made(path, rename, ctx);
                    Reply::none()
                }
                AfterRead::Search(text) => self.search_in_place(text, ctx),
                AfterRead::New(_) if self.unread.is_some() => Reply::none(),
                AfterRead::New(cmd) => self.run(cmd, ctx),
                AfterRead::LeaveAddress(_) if self.focus == Focus::Address => {
                    self.focus = Focus::View;
                    self.sync_nav_row();
                    Reply::redraw()
                }
                AfterRead::LeaveAddress(_) => Reply::none(),
            });
        }
        reply
    }

    /// [`Explorer::refresh`] the user asked for: F5, View > Refresh, and Enter on the address
    /// already shown. It also reads the shown songs' tags and Computer's drives again.
    pub(crate) fn refresh_asked(&mut self, ctx: &mut Ctx) -> Reply {
        self.media.stale(&self.items);
        if self.place == Place::Computer {
            self.scan_drives(ctx);
        }
        self.refresh(ctx)
    }

    /// Re-list the current place, keeping the selection by path and leaving the
    /// history alone. The Folders tree reads the place's node again.
    pub fn refresh(&mut self, ctx: &mut Ctx) -> Reply {
        if !self.views() {
            return Reply::none();
        }
        let here = self.place.clone();
        // An archive's node is read once its listing is, as one that fails would empty it.
        if !matches!(here, Place::Archive(..)) {
            self.refill_tree_node(&here, ctx);
        }
        if let Some(reply) = self.search_again(ctx) {
            return reply;
        }
        if self.reading.as_ref().is_some_and(|r| r.key.0 != self.place) {
            // The place being read is newer than the listing shown.
            return Reply::none();
        }
        let here = self.place.clone();
        if let Some(reply) = self.leave_drive(ctx) {
            return reply;
        }
        self.keeping_view(ctx, |ex, ctx| ex.show(here, ctx))
    }

    /// Runs `list`, a listing of the place shown, keeping the selection, a rename in progress
    /// and the scroll position. A selection that left whole goes by [`Explorer::hand_on`].
    pub(crate) fn keeping_view(
        &mut self,
        ctx: &mut Ctx,
        list: impl FnOnce(&mut Self, &mut Ctx) -> Reply,
    ) -> Reply {
        let (chosen, focused) = (self.selection_paths(), self.kept_focus());
        let listed: Vec<PathBuf> = match chosen.is_empty() {
            true => Vec::new(),
            false => self.items.iter().map(|it| it.path.clone()).collect(),
        };
        // The folder watch fires refreshes unasked; they keep the scroll position.
        let (top, left) = (self.sv_layout.shown_top(&self.sv), self.sv.left);
        // A rename in progress survives the re-listing, by path: the folder watch
        // fires one the instant New > Folder writes its folder.
        let editing = self
            .sv
            .edit
            .as_ref()
            .and_then(|(i, ed)| self.items.get(*i).map(|it| (it.path.clone(), ed.clone())));
        // The listing drops the selection for a moment, and the note with it.
        let said = self.start_menu_said.take();
        let reply = list(self, ctx);
        self.reselect(&chosen, focused);
        self.start_menu_said = said;
        if let Some((path, ed)) = editing
            && let Some(j) = self.index_of(&path)
        {
            self.sv.edit = Some((j, ed));
        }
        self.restore_scroll(top, left, ctx);
        self.hand_on(chosen, listed, ctx);
        self.departures.spend();
        self.refresh_chrome(ctx);
        reply
    }

    /// After a re-listing that dropped every entry of the selection `chosen` of the listing
    /// `listed`, selects what takes its place ([`departures::Heir`]), now or, for an empty `chosen`
    /// after an earlier one, once its report is in. An entry the Search field only narrows out of
    /// view leaves the selection empty, as does one a drag took away.
    fn hand_on(&mut self, chosen: Vec<PathBuf>, listed: Vec<PathBuf>, ctx: &Ctx) {
        if !self.sv.selection.set.is_empty() {
            return self.departures.settle();
        }
        let mut departures = std::mem::take(&mut self.departures);
        let narrowed: HashSet<&Path> = match self.narrow.applied.is_empty() {
            true => HashSet::new(),
            false => (self.all_items().iter()).map(|it| &*it.path).collect(),
        };
        if chosen.is_empty() {
            departures.relisted(|p| self.index_of(p).is_some() || narrowed.contains(p));
        } else {
            let left: Vec<&PathBuf> =
                (chosen.iter()).filter(|p| !narrowed.contains(p.as_path())).collect();
            departures.lose(&left, &self.dragged.iter().collect(), listed);
            self.close_menus();
        }
        self.departures = departures;
        match self.departures.heir(|p| self.index_of(p)) {
            None => {}
            Some(departures::Heir::Next(i)) => {
                self.sv.selection.set_only(Some(i));
                self.departures.settle();
                let lay = self.layout(ctx);
                let sl = self.view_layout(lay.view, ctx);
                shellview::follow(&mut self.sv, &sl);
            }
            Some(departures::Heir::Focus(i)) => {
                self.sv.selection.focus.get_or_insert(i);
                self.sv.selection.placed = true;
            }
        }
    }

    /// False once the window closed, and in a process of one job: nothing is listed or watched.
    pub(crate) fn views(&self) -> bool {
        !self.closing && !self.alone
    }

    /// The listing before stays up until a read that takes longer than [`LIST_WAIT`] lands
    /// ([`Explorer::take_read`]). A search under way or shown ends here.
    pub fn show(&mut self, place: Place, ctx: &mut Ctx) -> Reply {
        if !self.views() {
            return Reply::none();
        }
        let ended = self.search.cancel();
        if ended || place != self.place {
            self.leave_search_field();
            self.narrow = search::Narrow::default();
        }
        if ended {
            self.refresh_chrome(ctx);
        }
        self.opened_to_search &= place == self.place;
        self.search_job = None;
        let archive = |p: &Place| match p {
            Place::Archive(file, _) => Some(file.clone()),
            _ => None,
        };
        if archive(&place) != archive(&self.place) {
            // A listing of the archive left is stopped, and a read of it is not joined later.
            if archive(&self.place).is_some() {
                self.archives.cancel();
            }
            self.left.retain(|r| archive(&r.key.0).is_none());
        }
        let key = (place, self.folders.show_hidden, ctx.icons.scale());
        // A read of the same place under another hidden-files setting or scale hands its work on.
        let mut carried = Vec::new();
        if let Some(mut r) = self.reading.take_if(|r| r.key != key) {
            if r.key.0 == key.0 {
                carried = std::mem::take(&mut r.after);
            }
            self.leave(r);
        }
        let mut joined = self.reading.take().or_else(|| {
            let i = self.left.iter().position(|r| r.key == key)?;
            Some(self.left.swap_remove(i))
        });
        let asked = self.wait_end.is_none() || joined.as_ref().is_some_and(|r| r.asked);
        // What waits on the read runs from `take_read`, once the listing is shown and outside any
        // `keeping_view` of this relist.
        if let Some(r) = joined.take_if(|r| !r.after.is_empty()) {
            return self.read_later(Reading { again: true, asked, ..r }, ctx);
        }
        let (begun, job, again, tells) = match joined {
            Some(r) => (r.begun, r.job, true, r.tells),
            None => {
                let (begun, job) = self.spawn_listing(key.0.clone(), ctx);
                (begun, job, false, None)
            }
        };
        if !carried.is_empty() {
            let (after, fresh) = (carried, !again);
            let r = Reading { key, job, begun, again, after, fresh, asked, tells };
            return self.read_later(r, ctx);
        }
        match job.wait(self.list_wait()) {
            Some(read) => {
                let reply = self.show_landed(read, asked, ctx);
                self.departures.landed(begun);
                if again {
                    self.read_again(ctx);
                }
                reply
            }
            None => {
                let (after, fresh) = (Vec::new(), false);
                let r = Reading { key, job, begun, again, after, fresh, asked, tells };
                self.read_later(r, ctx)
            }
        }
    }

    /// Leaves `r` to a wake. A relist that only a watch asks for does not put off what it tells.
    fn read_later(&mut self, mut r: Reading, ctx: &Ctx) -> Reply {
        // An archive may take that long to list.
        if self.wait_end.is_none() && r.key.0.path().is_some() {
            r.tells = self.tells(ctx);
        }
        self.reading = Some(r);
        Reply::none()
    }

    /// When a place asked for now is said not to answer.
    pub(crate) fn tells(&self, ctx: &Ctx) -> Option<Instant> {
        let at = Instant::now() + self.action_deadline;
        ctx.wake.wake_after(self.action_deadline);
        Some(at)
    }

    /// The read of the place or file `title` goes on, and shows or opens it once it answers.
    pub(crate) fn tell_silent(&mut self, title: &str, ctx: &mut Ctx) -> Reply {
        let text = reprisefs::deadline::not_responding(false, false);
        self.message_box(title, text, ctx)
    }

    /// Keeps `r`, a read of a place navigated away from, for a visit back to join, dropping the
    /// left reads that have landed.
    pub(crate) fn leave(&mut self, mut r: Reading) {
        r.after.clear();
        self.left.retain(|l| l.job.take().is_none());
        if r.job.take().is_none() {
            self.left.push(r);
        }
    }

    /// Starts another read of the place shown without waiting for it: what a relist that joined
    /// an older read asked for.
    fn read_again(&mut self, ctx: &Ctx) {
        let place = self.place.clone();
        let (begun, job) = self.spawn_listing(place.clone(), ctx);
        self.reading = Some(Reading {
            asked: false,
            ..Reading::new((place, self.folders.show_hidden, ctx.icons.scale()), begun, job)
        });
    }

    /// Starts the read of `place` on a listing thread that wakes the window once it answers, with
    /// the listing's number ([`departures::Departures::begin`]).
    /// While a test holds listings, it waits for the test's write lock to drop first.
    fn spawn_listing(&mut self, place: Place, ctx: &Ctx) -> (u64, Job<Read>) {
        let begun = self.departures.begin();
        let read = self.reader(place, ctx);
        #[cfg(test)]
        if let Some(gate) = self.held_listings.clone() {
            let job = Job::spawn(Some(&ctx.wake), move || {
                drop(gate.read());
                read()
            });
            return (begun, job);
        }
        (begun, Job::spawn(Some(&ctx.wake), read))
    }

    /// The read of `place` for a listing's thread.
    pub(crate) fn reader(
        &self,
        mut place: Place,
        ctx: &Ctx,
    ) -> impl FnOnce() -> Read + Send + 'static {
        let (globs, show_hidden) = (self.globs.clone(), self.folders.show_hidden);
        let (drives, volumes) = (self.drives.clone(), self.volumes.clone());
        let shares = self.shares.shares.clone();
        let portable = self.portable.clone();
        let late = self.late_homes.clone();
        let scale = ctx.icons.scale();
        let sizes = shellview::listing_px(self.sv.mode, ctx.theme.text);
        let archives = self.archives.clone();
        move || {
            let begun = std::time::Instant::now();
            let opened = match place {
                // A test's Computer does not depend on who has an account on the machine.
                Place::Computer if !cfg!(test) => reprisefs::opened::by_others(&late),
                _ => Vec::new(),
            };
            let devices = place::Devices {
                drives: &drives,
                volumes: &volumes,
                shares: &shares,
                portable: &portable,
                opened: &opened,
            };
            let mut listed = match &mut place {
                Place::Archive(file, inner) => {
                    let seen = Seen::of([file.to_path_buf()]);
                    let archive = (&**file, inner);
                    let listed = place::archive_listing(&archives, archive, &globs, show_hidden);
                    Listed { seen, ..listed }
                }
                place => list(place, &globs, show_hidden, devices),
            };
            let icons = place::read_icons(&listed.items, &opened, sizes, scale);
            listed.took = begun.elapsed();
            Read { place, listed, icons, sizes, templates: Some(place::templates()) }
        }
    }

    /// Shows a place read late ([`Explorer::show`]), keeping the view when it is the one shown.
    pub(crate) fn take_read(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let r = self.reading.as_mut()?;
        let Some(read) = r.job.take() else {
            r.tells.take_if(past)?;
            let place = r.key.0.clone();
            return Some(self.tell_silent(&self.title_of(&place), ctx));
        };
        let Reading { begun, again, after, fresh, asked, .. } = self.reading.take()?;
        self.departures.landed(begun);
        let reply = if read.place == self.place {
            self.keeping_view(ctx, |ex, ctx| ex.show_landed(read, asked, ctx))
        } else {
            self.show_read(read, ctx)
        };
        // A relist joined this read after it started, so what waits on the listing waits on the
        // read it asked for, once.
        let reply = match (again, fresh || after.is_empty()) {
            (true, false) => {
                self.read_again(ctx);
                if let Some(r) = &mut self.reading {
                    (r.after, r.fresh) = (after, true);
                }
                reply
            }
            (true, true) => {
                self.read_again(ctx);
                reply.and(self.run_after(after, ctx))
            }
            (false, _) => reply.and(self.run_after(after, ctx)),
        };
        self.follow_tab_view(ctx);
        Some(reply)
    }

    /// An archive that a program is still writing does not read for a moment: what stands stays,
    /// without a box, unless the read was `asked` for. The next change reads it again.
    fn show_landed(&mut self, read: Read, asked: bool, ctx: &mut Ctx) -> Reply {
        let failed = matches!(read.listed.error, Some(place::Unread::Why(_)));
        if failed && !asked && read.place == self.place {
            return Reply::none();
        }
        self.show_read(read, ctx)
    }

    pub(crate) fn show_read(&mut self, read: Read, ctx: &mut Ctx) -> Reply {
        let seen_empty = match &self.whole {
            Some(whole) => whole.listed.items.is_empty(),
            None => self.items.is_empty(),
        };
        let read = match self.search.shown() {
            Some(_) => {
                self.whole = None;
                read
            }
            None => self.keep_whole(read, ctx),
        };
        let Read {
            place,
            listed: Listed { items, groups, error, zip_writes, extract_to, hidden, took, seen },
            icons: read_icons,
            sizes,
            templates,
        } = read;
        if let Some(templates) = templates {
            self.templates = templates;
            self.wear_new_icons(ctx);
        }
        self.search_view();
        // A folder opens on its own sort, Show in Groups and view; search results keep theirs,
        // and a tab put back the view it showed when its folder keeps none.
        let moved = place != self.place;
        if moved {
            self.departures.leave();
            self.close_menus();
            self.settings.follow_folder(place.sort_key().as_deref());
            let tab_put = self.settings.view.is_none()
                && (self.tab_view.as_ref()).is_some_and(|t| t.place == place);
            if !tab_put {
                let view = self.settings.folder_view(pane::kind_view(&self.roots, &place));
                match &mut self.folder_mode {
                    Some(mode) => *mode = view,
                    None => self.sv.set_mode(view),
                }
            }
        }
        self.settings.plays = pane::Plays::of(&self.roots, &place);
        self.settings.pictures = pane::is_pictures(&self.roots, &place);
        // A place, a kind of listing or a folder seen empty opens afresh; a re-listing keeps Name.
        let fresh = self.set_columns(&place) || moved || seen_empty;
        if moved && self.search.shown().is_none() && self.folder_columns() {
            self.sv.sort = Some(self.settings.folder_sort());
        }
        // A file still being copied grows and leaves its folder's time. No search is run again.
        let again = self.search.shown().is_none().then(|| {
            let same = |it: &Item| {
                let was = self.item_index.get(&it.path).map(|&i| &self.items[i]);
                was.is_some_and(|was| (was.size, was.modified) == (it.size, it.modified))
            };
            let same = items.len() == self.items.len() && items.iter().all(same);
            !same && !moved && self.generation > 0
        });
        self.unread = error.clone();
        self.hidden_count = hidden;
        self.put_items(&place, items, groups, read_icons, sizes, ctx);
        if matches!(error, Some(place::Unread::Locked | place::Unread::Why(_))) {
            self.show_note(None, NoteAct::None);
        }
        self.zip_writes = zip_writes;
        self.extract_to = extract_to;
        self.link_status = None;
        // A bin item's sheet goes once its item is no longer listed as it was.
        let stale_sheet =
            self.props.as_ref().and_then(|p| p.restore.as_ref()).is_some_and(|item| {
                !self
                    .all_items()
                    .iter()
                    .any(|it| it.path == item.path && it.trashed.as_deref() == item.record.as_ref())
            });
        let closed = match stale_sheet {
            true => self.close_props(ctx),
            false => Reply::none(),
        };
        if fresh {
            self.fit_name(ctx);
        }
        let relisted = place == self.place;
        self.place = place.clone();
        let on_drive = (place.on_disk()).and_then(|p| reprisefs::places::drive_root(&p));
        // A relist that ran into the unmount keeps the drive for the next look to miss.
        if !relisted || on_drive.is_some() {
            self.on_drive = on_drive;
        }
        if !relisted {
            self.refill_address_rows(ctx);
        }
        self.tabs.set_label(self.title_of(&place));
        self.wear_tab_icons(ctx);
        self.resort();
        if place == Place::Computer {
            self.read_space(ctx);
        }
        self.read_folder_free(ctx);

        let icon = self.address_icon(ctx);
        // A relist of the place shown (the folder watch fires them unasked) leaves the field
        // alone while it has the keyboard: its caret, selection and typing stay.
        let text = place.address_in(&self.shares.shares);
        let typing = self.focus == Focus::Address
            && (text == self.address_placed || self.address_edited(&self.address));
        if relisted && typing {
            self.address.combo.icon = icon.clone();
            self.sync_nav_place(&text, icon);
            self.sync_nav_row();
        } else {
            self.reset_address(&text, icon);
        }
        // A folder that did not read unfolds nothing. From one that is gone, as in a tab behind
        // whose drive was ejected, the window goes on ([`Explorer::follow_gone`]); one that is still
        // there stays shown.
        if !matches!(self.unread, Some(place::Unread::Failed)) {
            if relisted && self.unread.is_none() && matches!(place, Place::Archive(..)) {
                self.refill_tree_node(&place, ctx);
            }
            self.tree_follow(&place, ctx);
            // An empty mount's node lost its + as it opened, and only its own read gives it back.
            let node = self.tree_path_of(&place).and_then(|p| self.tree.node(&p));
            if !relisted
                && self.is_mount(&place)
                && node.is_some_and(|n| !n.has_children && n.children.is_empty())
            {
                self.refill_tree_node(&place, ctx);
            }
        }
        // The listing is new: every earlier thumbnail request is stale.
        self.generation += 1;
        self.thumbs.cancel_all(self.generation);
        self.refresh_chrome(ctx);
        self.hide_tip();
        self.request_thumbs(ctx);
        if matches!((&place, &error), (Place::Archive(..), Some(place::Unread::Locked))) {
            self.show_note(Some(zipkey::locked_note()), NoteAct::Password);
        }
        let failed = match (&place, error) {
            (Place::Archive(file, _), Some(place::Unread::Locked)) => {
                self.ask_zip_key(file.clone(), ctx)
            }
            (Place::Archive(file, _), Some(place::Unread::Why(why))) => {
                self.archive_open_failed(file, why, ctx)
            }
            _ => Reply::none(),
        };
        if let Some(w) = self.watch.as_mut() {
            match (&place, place.path()) {
                (Place::RecycleBin, Some(_)) => {
                    let add = w.watch_all_later().since(seen);
                    drop(Job::spawn(None, move || add.run(&place::bin_watches())));
                }
                (Place::Archive(file, _), _) => {
                    let add = w.watch_written_later().since(seen);
                    let dir = file.parent().unwrap_or(file).to_path_buf();
                    let named = [(dir, file.file_name().map(std::ffi::OsString::from))];
                    drop(Job::spawn(None, move || add.run(&named)));
                }
                (_, Some(dir)) => {
                    let add = w.watch(&dir).since(seen);
                    drop(Job::spawn(None, move || add.run_then_ask(took, again)));
                }
                (_, None) => w.clear(),
            }
        }
        Reply { redraw: true, ..closed.and(failed) }
    }

    /// While the Search field narrows the view, keeps `read` as the whole listing of its place and
    /// gives back the part of it the view shows, with the templates read beside it.
    fn keep_whole(&mut self, mut read: Read, ctx: &mut Ctx) -> Read {
        if self.narrow.applied.is_empty() {
            self.whole = None;
            return read;
        }
        read.icons.put(&mut ctx.icons);
        let editing = self.editing_path();
        let (listed, icons) = self.narrow.view(&read, editing.as_deref());
        let shown = Read {
            place: read.place.clone(),
            listed,
            icons,
            sizes: read.sizes,
            templates: read.templates.take(),
        };
        self.whole = Some(read);
        shown
    }

    /// The items of the place shown, whatever the Search field narrows the view to.
    pub(crate) fn all_items(&self) -> &[Item] {
        match &self.whole {
            Some(whole) if whole.place == self.place => &whole.listed.items,
            _ => &self.items,
        }
    }

    /// Narrows the place's whole listing to the Search field's text again, in memory: nothing is
    /// read, and a read still out stays the only one. An emptied field gives the view the whole
    /// listing back.
    pub(crate) fn renarrow(&mut self, ctx: &mut Ctx) -> Reply {
        let place = self.place.clone();
        let (listed, icons, sizes) = if self.narrow.applied.is_empty() {
            let Some(whole) = self.whole.take().filter(|w| w.place == place) else {
                return Reply::none();
            };
            (whole.listed, whole.icons, whole.sizes)
        } else {
            if self.whole.as_ref().is_none_or(|w| w.place != place) {
                self.whole = Some(self.shown_read(ctx));
            }
            let editing = self.editing_path();
            let Some(whole) = self.whole.as_ref() else {
                return Reply::none();
            };
            let (listed, icons) = self.narrow.view(whole, editing.as_deref());
            (listed, icons, whole.sizes)
        };
        self.put_kept(listed, icons, sizes, ctx)
    }

    /// Shows part of what a read of the place shown brought.
    pub(crate) fn put_kept(
        &mut self,
        listed: Listed,
        icons: ReadIcons,
        sizes: [i32; 4],
        ctx: &mut Ctx,
    ) -> Reply {
        let place = self.place.clone();
        self.keeping_view(ctx, |ex, ctx| {
            ex.put_items(&place, listed.items, listed.groups, icons, sizes, ctx);
            ex.resort();
            ex.generation += 1;
            ex.thumbs.cancel_all(ex.generation);
            ex.request_thumbs(ctx);
            Reply::redraw()
        })
    }

    /// The whole listing the view shows, as a read of it: where a narrowing starts from.
    pub(crate) fn shown_read(&self, ctx: &Ctx) -> Read {
        Read {
            place: self.place.clone(),
            listed: Listed {
                items: self.items.clone(),
                groups: (self.sv.groups.iter())
                    .filter(|_| self.listed_groups)
                    .map(|g| (g.title.clone(), g.first))
                    .collect(),
                error: None,
                zip_writes: self.zip_writes,
                extract_to: self.extract_to.clone(),
                hidden: self.hidden_count,
                ..Listed::default()
            },
            icons: self.looks.keeping(&vec![true; self.items.len()]),
            sizes: shellview::listing_px(self.sv.mode, ctx.theme.text),
            templates: None,
        }
    }

    /// Whether a count of the items says nothing: the window's first listing is still read, or the
    /// folder did not list.
    pub(crate) fn uncounted(&self) -> bool {
        self.items.is_empty() && (self.generation == 0 || self.unread.is_some())
    }

    /// The path of the item whose name is being edited.
    fn editing_path(&self) -> Option<PathBuf> {
        let (i, _) = self.sv.edit.as_ref()?;
        Some(self.items.get(*i)?.path.clone())
    }

    /// Fills the view with `items` of `place` in their `groups`, their icons read as `read_icons`
    /// at `sizes`, keeping the thumbnails of unchanged images when the place stays.
    fn put_items(
        &mut self,
        place: &Place,
        items: Vec<Item>,
        groups: Vec<(String, usize)>,
        read_icons: ReadIcons,
        sizes: [i32; 4],
        ctx: &mut Ctx,
    ) {
        let is_12h = reprisefs::locale::is_12h();
        let searched = self.search.shown().is_some();
        read_icons.put(&mut ctx.icons);
        let drawn = self.drawn_sizes();
        // Resolved up front: `item_icon_with` asks what the theme carries, and the icons below want the cache mutable.
        let names: Vec<String> = items
            .iter()
            .zip(&read_icons.own)
            .map(|(it, own)| match Place::of_row(&it.path) {
                Some(p) => p.icon_name().to_string(),
                None => {
                    reprisefs::icons::item_icon_with(it, own.as_deref(), &self.specials, &|n| {
                        ctx.icons.has_unread(n)
                    })
                }
            })
            .collect();
        // A re-listing of the same place keeps the thumbnails and sizes of unchanged images,
        // so a download finishing in a picture folder doesn't redecode the rest.
        let mut kept = HashMap::new();
        self.media.relisted(&items, *place == self.place);
        if *place == self.place {
            for (it, e) in self.items.iter().zip(self.sv.entries.iter_mut()) {
                let thumb = (e.thumb.take(), e.tile.take());
                if thumb.0.is_some() || self.image_dims.contains_key(&it.path) {
                    let stamp = (it.size, it.modified, it.changed);
                    kept.insert(it.path.clone(), (stamp, thumb));
                }
            }
        }
        let pictures: HashMap<PathBuf, PathBuf> = (items.iter().zip(&read_icons.pictures))
            .filter_map(|(it, p)| Some((it.path.clone(), p.clone()?)))
            .collect();
        let shown: Vec<String> = items.iter().map(|it| self.row_name(it)).collect();
        let mut icons = (ListingIcons::default().with_sizes(sizes)).drawing(drawn).unread();
        self.sv.hot = None;
        // Thousands of hits share a few folders.
        let mut folders: HashMap<&Path, String> = HashMap::new();
        let entries = items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let [icon, icon32, icon48, thumb_icon] = icons.get(&mut ctx.icons, &names[i]);
                let mut e = Entry {
                    id: i as u64,
                    name: shown[i].clone(),
                    // `name` is the label already.
                    hidden_ext: String::new(),
                    icon,
                    icon32,
                    icon48,
                    thumb_icon,
                    // Thumbnails arrive later from the `thumbs` worker, or are carried over below.
                    thumb: None,
                    tile: None,
                    is_dir: it.is_dir,
                    link: it.is_link || it.shortcut.is_some(),
                    broken: it.broken_link,
                    cut: self.fades(&it.path),
                    hidden: it.hidden,
                    size: it.size,
                    sized: it.is_folder() && place::sized(it),
                    kind: it.kind.clone(),
                    modified: it
                        .modified
                        .map(|s| reprisefs::listing::date_text(s, is_12h))
                        .unwrap_or_default(),
                    mtime: it.modified,
                    detail: Vec::new(),
                    folder: match &it.trashed {
                        Some(t) => t.original.parent(),
                        None => it.path.parent().filter(|_| searched),
                    }
                    .map(|d| {
                        let shown = folders.entry(d).or_insert_with(|| place::shown(d));
                        shown.clone()
                    })
                    .unwrap_or_default(),
                    deleted: it
                        .trashed
                        .as_ref()
                        .and_then(|t| t.deleted)
                        .map(|s| reprisefs::listing::date_text(s, is_12h))
                        .unwrap_or_default(),
                    track: String::new(),
                    title: String::new(),
                    artist: String::new(),
                    album: String::new(),
                    length: String::new(),
                    taken: String::new(),
                    dimensions: String::new(),
                    space: None,
                };
                mediaprobe::song_cells(&mut e, self.media.of(it));
                mediaprobe::picture_cells(&mut e, self.media.of(it), is_12h);
                e.detail = shellview::tile_detail(&e);
                e
            })
            .collect();
        self.sv.set_entries(entries);
        self.list_icons.listed(icons, ctx.icons.scale());
        // A photo read in another listing is not read again.
        let mut dims: HashMap<PathBuf, (u32, u32)> = (items.iter().filter(|it| it.is_image()))
            .filter_map(|it| Some((it.path.clone(), self.media.of(it)?.dimensions?)))
            .collect();
        for (it, e) in items.iter().zip(self.sv.entries.iter_mut()) {
            let Some((stamp, (thumb, tile))) = kept.remove(&it.path) else {
                continue;
            };
            if it.is_dir {
                let picture = pictures.get(&it.path);
                if picture.is_some() && picture == self.pictures.get(&it.path) {
                    e.thumb = thumb;
                }
                continue;
            }
            let Some(&d) = self.image_dims.get(&it.path) else {
                continue;
            };
            if stamp == (it.size, it.modified, it.changed) {
                (e.thumb, e.tile) = (thumb, tile);
                e.detail = shellview::image_detail(d, &it.kind);
                dims.insert(it.path.clone(), d);
            }
        }
        self.image_dims = dims;
        self.picture_folders = HashMap::new();
        for (folder, picture) in &pictures {
            let folders = self.picture_folders.entry(picture.clone()).or_default();
            folders.push(folder.clone());
        }
        self.pictures = pictures;
        self.dims_asked.clear();
        if !self.titles.is_empty() {
            let listed: HashSet<&PathBuf> = items.iter().map(|it| &it.path).collect();
            self.titles.retain(|path, _| listed.contains(path));
        }
        self.no_size.clear();
        self.selected_thumb = None;
        self.listed_groups = !groups.is_empty();
        self.sv.groups = groups.into_iter().map(|(title, first)| Group { title, first }).collect();
        self.sv.selection.clear();
        self.sv.edit = None;
        self.sv.marquee = None;
        self.sv.top = 0;
        self.sv.left = 0;
        let note = |text| shellview::Note { text, ..Default::default() };
        let unread = match &self.unread {
            Some(place::Unread::Failed) => Some(tr!("folder-unreadable")),
            Some(place::Unread::Denied) => Some(tr!("folder-denied")),
            Some(place::Unread::Silent(why)) => Some(tr!("folder-silent", why = why.as_str())),
            Some(why) => why.missing_text(),
            None => None,
        };
        let (shown, act) = match (items.is_empty(), self.narrow.applied.is_empty()) {
            (false, _) => (None, NoteAct::None),
            (true, false) => (
                Some(shellview::Note {
                    labels: search::again_labels(),
                    ..note(match search::Search::searches(place) {
                        true => tr!("search-no-match-here"),
                        false => shellview::no_match(),
                    })
                }),
                NoteAct::SearchAgain,
            ),
            (true, true) if searched => (Some(note(tr!("search-no-results"))), NoteAct::None),
            (true, true) => {
                let text = unread.unwrap_or_else(|| match self.hidden_count {
                    0 => tr!("folder-empty"),
                    n => tr!("folder-only-hidden", count = n),
                });
                (Some(note(text)), NoteAct::None)
            }
        };
        self.show_note(shown, act);
        self.marquee_from = self.marquee_from.take().filter(|_| *place == self.place);
        if self.marquee_from.is_some() || self.drag.is_some() {
            let now: HashMap<&Path, usize> =
                (items.iter().enumerate()).map(|(i, it)| (it.path.as_path(), i)).collect();
            let now: Vec<Option<usize>> =
                (self.items.iter()).map(|it| now.get(it.path.as_path()).copied()).collect();
            self.renumber_held(&now);
        }
        self.items = items;
        self.looks = read_icons;
    }

    /// Row `i` is row `now[i]` from here on, or gone: what a held button keeps by row follows.
    pub(crate) fn renumber_held(&mut self, now: &[Option<usize>]) {
        let to = |i: usize| now.get(i).copied().flatten();
        if let Some(m) = &mut self.marquee_from {
            m.renumber(to);
        }
        if let Some(d) = &mut self.drag {
            d.items = d.items.iter().filter_map(|&i| to(i)).collect();
        }
    }

    /// Search results open in Details, whose In Folder column tells same-named hits apart, and
    /// keep a view picked over them; the folder's listing brings back the folder's own view.
    fn search_view(&mut self) {
        let searched = self.search.shown().is_some();
        if searched && self.folder_mode.is_none() {
            self.folder_mode = Some(self.sv.mode);
            self.sv.set_mode(shellview::Mode::Details);
        } else if !searched && let Some(mode) = self.folder_mode.take() {
            self.sv.set_mode(mode);
        }
    }
}
