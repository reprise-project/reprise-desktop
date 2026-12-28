//! Open, Open in New Tab and Open in New Window over several picked items.

use crate::place::{self, Place};
use crate::shares::Asking;
use crate::{Explorer, Follow, Opened};
use repriseapp::{Ctx, Reply};
use reprisefs::listing::Item;
use reprisefs::program::{Confirm, OPEN_UNASKED, open_many_text, open_many_title};
use reprisekit::tr;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

/// Several items opened together: those ready to start wait for the questions about the others
/// ([`Explorer::open_held`]).
pub(crate) struct Pick {
    /// The items, and the files and AppImages opening them went on to.
    pub paths: HashSet<PathBuf>,
    pub ready: Vec<(PathBuf, Opened)>,
    /// When the wait for the items' reads ends, from the first one out on.
    reads_end: Option<Instant>,
}

impl Explorer {
    /// After a question when they are more than [`OPEN_UNASKED`]; `only_folders` leaves the files out.
    pub(crate) fn open_picked(&mut self, to: Follow, only_folders: bool, ctx: &mut Ctx) -> Reply {
        // A server connects in this tab, so several have nowhere to go.
        if matches!(self.place, Place::Network(_)) {
            return Reply::none();
        }
        let picked = self.sv.selection.set.iter();
        let items: Vec<Item> = (picked.filter_map(|&i| self.items.get(i)))
            .filter(|it| it.is_dir || !only_folders)
            .cloned()
            .collect();
        let opens = items.iter().filter(|it| !self.waits_for_mount(it)).count();
        if opens <= OPEN_UNASKED {
            return self.open_items(items, to, ctx);
        }
        let about = Asking::OpenMany(items, to);
        self.ask_yes_no(open_many_title(), open_many_text(opens), about, ctx)
    }

    /// A folder opens `to` a tab or window of its own, an archive that opens as one in a tab. This
    /// tab stays where it is, as the paths of a compressed folder's items name them only from
    /// there. A box names the drives left out.
    pub(crate) fn open_items(&mut self, items: Vec<Item>, to: Follow, ctx: &mut Ctx) -> Reply {
        let open = repriseconf::current().script_open;
        let how = Confirm::on_open(repriseconf::current().confirm_scripts);
        self.app_index.ready();
        let mut reply = Reply::none();
        let (unmounted, items): (Vec<Item>, Vec<Item>) =
            items.into_iter().partition(|it| self.waits_for_mount(it));
        if items.len() > 1 {
            self.picks.push(Pick {
                paths: items.iter().map(|it| it.path.clone()).collect(),
                ready: Vec::new(),
                reads_end: None,
            });
        }
        let until = Instant::now() + self.list_wait();
        for mut it in items {
            reply = reply.and(self.waiting_until(until, |ex| {
                if ex.opens_as_archive(&it) {
                    ex.open_in_new_tab(Place::Archive(it.path, Default::default()), ctx)
                } else if it.is_dir {
                    ex.resolve_link(&mut it, ctx);
                    let in_archive = ex.place.archive_entry(&it.path).is_some();
                    ex.open_beside(&it, if in_archive { Follow::NewTab } else { to }, ctx)
                } else {
                    ex.open_item(it, open, how, Follow::NewTab, ctx)
                }
            }));
        }
        reply = reply.and(self.open_held(ctx));
        let Some(first) = unmounted.first() else {
            return reply;
        };
        let text = tr!("open-many-unmounted", count = unmounted.len(), name = first.label());
        reply.and(self.message_box(&open_many_title(), text, ctx))
    }

    /// Starts the programs of each [`Pick`] once its items have been read, or
    /// [`Explorer::action_deadline`] has passed, and no box is up for a program's window to cover.
    /// An item read later starts on its own.
    pub(crate) fn open_held(&mut self, ctx: &mut Ctx) -> Reply {
        let now = Instant::now();
        let (closing, asks) = (self.closing, !self.dialogs.is_empty());
        let (opening, wait) = (&self.opening, self.action_deadline);
        let start = |pick: &mut Pick| {
            let reads = opening.iter().any(|o| pick.paths.contains(&o.at));
            let reads = reads
                && now
                    < *pick.reads_end.get_or_insert_with(|| {
                        ctx.wake.wake_after(wait);
                        now + wait
                    });
            closing || !reads && !asks
        };
        let ready: Vec<Pick> = self.picks.extract_if(.., |p| start(p)).collect();
        let reply = (ready.into_iter().flat_map(|p| p.ready))
            .fold(Reply::none(), |reply, (path, opened)| reply.and(self.go_on(&path, opened, ctx)));
        // Its box would hold back what still waits.
        match self.picks.is_empty() {
            true => reply.and(self.tell_unopened(ctx)),
            false => reply,
        }
    }

    /// A Desktop row with no folder, such as Computer, gets its tab or window too.
    pub(crate) fn open_beside(&mut self, it: &Item, to: Follow, ctx: &mut Ctx) -> Reply {
        match Place::of_row(&it.path) {
            Some(place) if matches!(to, Follow::OwnWindow | Follow::NewWindow) => {
                self.window_on(&place)
            }
            _ => self.open_folder(it, to, ctx),
        }
    }

    /// Whether `it` is a drive or phone to mount first, which then opens in this tab.
    fn waits_for_mount(&self, it: &Item) -> bool {
        self.place == Place::Computer
            && (place::unmounted_volume(&self.volumes, it).is_some()
                || self.row_device(it).is_some_and(|d| d.mount.is_none()))
    }

    fn opens_as_archive(&self, it: &Item) -> bool {
        !it.is_dir
            && it.shortcut.is_none()
            && self.place.archive_entry(&it.path).is_none()
            && (self.globs.mime_of_name(&it.name))
                .is_some_and(|m| reprisefs::archive::opens_as_folder(&m, &self.app_index))
    }

    /// Puts what the link `it` names in its place, as only one link is followed at a time
    /// ([`Explorer::take_followed`]); a target slow to answer opens by the link's own path.
    fn resolve_link(&self, it: &mut Item, ctx: &Ctx) {
        if !std::mem::take(&mut it.is_link) {
            return;
        }
        let link = it.path.clone();
        if let Ok(Ok(target)) = self.read_job(ctx, move || std::fs::canonicalize(link)) {
            it.path = target;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Command;
    use std::sync::Arc;

    /// A window on a folder of `folders` folders, a text file and an archive, all picked.
    fn picked(folders: usize) -> (tempfile::TempDir, Ctx, Explorer) {
        let dir = tempfile::tempdir().expect("a temp dir");
        for i in 0..folders {
            std::fs::create_dir(dir.path().join(format!("folder {i}"))).expect("mkdir");
        }
        std::fs::write(dir.path().join("notes.txt"), "x").expect("write");
        std::fs::write(dir.path().join("pack.zip"), "x").expect("write");
        let (ctx, mut ex) = crate::tests::folder_window(dir.path());
        ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([
            "50:text/plain:*.txt\n50:application/zip:*.zip\n",
        ]));
        ex.sv.selection.set = (0..folders + 2).collect();
        (dir, ctx, ex)
    }

    fn tab_places(ex: &Explorer) -> Vec<Place> {
        let behind = ex.tabs.list.iter().skip(1);
        behind.map(|t| t.place.clone()).collect()
    }

    #[test]
    fn open_opens_every_picked_folder_and_archive_in_a_tab_of_its_own() {
        let (dir, mut ctx, mut ex) = picked(2);
        std::os::unix::fs::symlink(dir.path().join("folder 1"), dir.path().join("link"))
            .expect("link");
        ex.run(Command::Refresh, &mut ctx);
        ex.sv.selection.set =
            (0..ex.items.len()).filter(|&i| ex.items[i].name != "notes.txt").collect();
        ex.folders.new_window = false;
        ex.open_selected(&mut ctx);
        let at = |name: &str| dir.path().join(name);
        let folder = |name: &str| Place::Folder(at(name));
        let want = [
            folder("folder 0"),
            folder("folder 1"),
            folder("folder 1"),
            Place::Archive(at("pack.zip"), Default::default()),
        ];
        assert_eq!(tab_places(&ex), want, "the link opens what it names");
        assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
    }

    #[test]
    fn open_in_new_window_leaves_the_picked_files_out() {
        let (dir, mut ctx, mut ex) = picked(2);
        let reply = ex.run(Command::OpenInNewWindow, &mut ctx);
        let window = |name: &str| {
            let folder = dir.path().join(name).into_os_string();
            vec!["reprise-explorer".into(), "--new-window".into(), folder]
        };
        assert_eq!(reply.spawn, [window("folder 0"), window("folder 1")]);
        assert_eq!(tab_places(&ex), []);
    }

    #[test]
    fn open_in_new_window_in_the_tree_opens_one_more_of_the_folder_on_view() {
        let (dir, mut ctx, mut ex) = picked(1);
        let here = Place::Folder(dir.path().to_path_buf());
        ex.folders.show_hidden = true;
        ex.build_tree(&mut ctx);
        ex.tree_follow(&here, &mut ctx);
        ex.node_menu(&mut ctx);
        let row = Command::Node(reprisefs::itemmenu::Verb::OpenInNewWindow);
        let new = ex.run(row, &mut ctx).spawn;
        let folder = dir.path().as_os_str();
        assert_eq!(new[0][1..], ["--new-window".as_ref(), folder]);
        let own = ex.followed(here, Follow::OwnWindow, &mut ctx).spawn;
        assert_eq!(own[0][1..], [folder], "a window on it comes forward");
    }

    #[test]
    fn open_takes_several_items_when_scripts_run_unasked_and_a_run_row_none() {
        let (_dir, mut ctx, mut ex) = picked(2);
        ex.folders.new_window = false;
        ex.sv.selection.set = (0..2).collect();
        let open = repriseconf::current().script_open;
        ex.open_selected_as(open, &mut ctx);
        assert_eq!(tab_places(&ex), []);
        ex.open_selection(open, Confirm::on_open(false), &mut ctx);
        assert_eq!(tab_places(&ex).len(), 2);
    }

    #[test]
    fn explore_over_several_folders_leaves_this_tab_where_it_is() {
        let (dir, mut ctx, mut ex) = picked(2);
        ex.folders.new_window = false;
        ex.run(Command::Explore, &mut ctx);
        let folder = |name: &str| Place::Folder(dir.path().join(name));
        assert_eq!(tab_places(&ex), [folder("folder 0"), folder("folder 1")]);
        assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
    }

    #[test]
    fn several_slow_items_are_waited_for_once_together() {
        let (dir, mut ctx, mut ex) = picked(0);
        for i in 0..4 {
            std::fs::write(dir.path().join(format!("more {i}.txt")), "x").expect("write");
        }
        ex.run(Command::Refresh, &mut ctx);
        ex.sv.selection.set =
            (0..ex.items.len()).filter(|&i| ex.items[i].name != "pack.zip").collect();
        let _held = crate::tests::Held::reads(&mut ex);
        let before = ex.waits.get();
        ex.open_selected(&mut ctx);
        assert_eq!((ex.opening.len(), ex.waits.get() - before), (5, 1));
    }

    #[test]
    fn a_held_enter_opens_once() {
        use reprisekit::textedit::keysym;
        let (dir, mut ctx, mut ex) = picked(2);
        let folder = dir.path().join("folder 0");
        std::fs::create_dir(folder.join("deeper")).expect("mkdir");
        ex.folders.new_window = false;
        ex.sv.selection.set = (0..2).collect();
        let enter = || crate::tests::key_in(keysym::RETURN);
        let mut send = |ev| ex.event(repriseapp::MAIN, ev, &mut ctx);
        send(repriseapp::Event::Key(enter()));
        send(repriseapp::Event::Key(enter()));
        send(repriseapp::Event::KeyUp(enter()));
        assert_eq!(tab_places(&ex).len(), 2, "the repeat opens nothing");
        ex.event(repriseapp::MAIN, repriseapp::Event::Key(enter()), &mut ctx);
        assert_eq!(tab_places(&ex).len(), 4, "a new press opens them again");

        ex.event(repriseapp::MAIN, repriseapp::Event::KeyUp(enter()), &mut ctx);
        ex.select_paths(std::slice::from_ref(&folder));
        ex.event(repriseapp::MAIN, repriseapp::Event::Key(enter()), &mut ctx);
        ex.event(repriseapp::MAIN, repriseapp::Event::Key(enter()), &mut ctx);
        assert_eq!(ex.place, Place::Folder(folder), "the repeat goes no deeper");
    }

    #[test]
    fn more_than_ten_items_open_only_after_a_yes() {
        let (_dir, mut ctx, mut ex) = picked(OPEN_UNASKED + 1);
        ex.run(Command::OpenInNewTab, &mut ctx);
        assert_eq!(tab_places(&ex), []);
        ex.question_answered(None, &mut ctx);
        assert_eq!(tab_places(&ex), []);
        ex.run(Command::OpenInNewTab, &mut ctx);
        ex.question_answered(Some(0), &mut ctx);
        assert_eq!(tab_places(&ex).len(), OPEN_UNASKED + 1);
    }
}
