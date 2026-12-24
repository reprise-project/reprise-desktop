//! The details pane's facts for what the view shows: the folder with nothing selected, one
//! item's own, or a count and size for several. Everything comes from the listing and the reads
//! already landed (a drive's space, an image's size); nothing here touches the file system.

use crate::Explorer;
use crate::place::Place;
use reprisefs::listing::Item;
use reprisefs::props::{short_size, short_size_floor};
use reprisekit::controls::detailspane::{self, Facts};
use reprisekit::icontheme::IconCache;
use reprisekit::raster::Canvas;
use reprisekit::theme::TextUnits;
use reprisekit::tr;

impl Explorer {
    /// The details pane shows the selection's facts, under the shell layout, and asks for a
    /// lone picture's thumbnail.
    pub(crate) fn sync_details(&mut self, ctx: &mut repriseapp::Ctx) {
        if self.shell_on {
            self.request_selected_thumb(ctx.icons.scale());
            let mut facts = self.facts_for(&mut ctx.icons, ctx.theme.text);
            if let Some(text) = self.mounting_text() {
                facts.subtitle = text;
            }
            self.details.set(facts);
        }
    }

    /// The details pane's facts for the selection, or the folder with none, its picture fitted
    /// to the pane at text size `u`.
    pub fn facts_for(&self, icons: &mut IconCache, u: TextUnits) -> Facts {
        let chosen: Vec<usize> = (self.sv.selection.set.iter().copied())
            .filter(|&i| i < self.items.len())
            .collect();
        let is_12h = reprisefs::locale::is_12h();
        match chosen[..] {
            [] => self.folder_facts(icons),
            [i] => Facts {
                icon: self.entry_picture(i, u).or_else(|| self.entry_icon(i)),
                ..self.item_facts(&self.items[i], is_12h)
            },
            ref many => Facts {
                icon: self.entry_icon(many[0]),
                title: tr!("details-pane-selected", count = many.len()),
                subtitle: String::new(),
                rows: self.several_facts(many, is_12h),
            },
        }
    }

    /// Several items: the span of their modified dates, and the size of the files among them
    /// (a folder's own contents are not walked) and of the Recycle Bin's folders.
    fn several_facts(&self, many: &[usize], is_12h: bool) -> Vec<(String, String)> {
        let chosen = || many.iter().map(|&i| &self.items[i]);
        let mut rows = Vec::new();
        let dates = chosen().filter_map(|it| it.modified);
        if let (Some(first), Some(last)) = (dates.clone().min(), dates.max()) {
            let when = |secs| reprisefs::props::format_pane_time(secs, is_12h);
            let (first, last) = (when(first), when(last));
            let span = match first == last {
                true => first,
                false => tr!("details-pane-date-span", first = first, last = last),
            };
            rows.push((tr!("details-pane-date-modified"), span));
        }
        let bytes: u64 = chosen()
            .filter(|it| crate::place::sized(it))
            .map(|it| it.size)
            .sum();
        rows.push((tr!("details-pane-size"), short_size(bytes)));
        rows
    }

    /// Nothing selected: the folder's icon ([`Explorer::place_icon_names`]) and name and how many items it
    /// lists (nothing for one that did not list), and its free space once read.
    fn folder_facts(&self, icons: &mut IconCache) -> Facts {
        let px = detailspane::ICON;
        // None while the best name still decodes.
        let icon = (self.place_icon_names(&self.place).into_iter())
            .find_map(|n| {
                icons
                    .get_unread(n, px)
                    .map_or(Some(None), |ic| ic.map(Some))
            })
            .flatten();
        let mut rows = Vec::new();
        let free = (self.place.path()).and_then(|dir| self.folder_free.of(&dir));
        if let Some(free) = free.filter(|_| self.place != Place::RecycleBin) {
            rows.push((tr!("details-pane-space-free"), short_size_floor(free)));
        }
        Facts {
            icon: icon.map(|ic| (*ic).clone()),
            title: self.title_of(&self.place),
            subtitle: match self.unread {
                Some(_) if self.items.is_empty() => String::new(),
                _ => tr!("details-pane-items", count = self.items.len()),
            },
            rows,
        }
    }

    /// One item's facts: its name and type, then what the listing knows of it.
    fn item_facts(&self, it: &Item, is_12h: bool) -> Facts {
        let mut rows = Vec::new();
        let when = |secs| reprisefs::props::format_pane_time(secs, is_12h);
        if let Some(m) = self.shown_media(it) {
            rows.extend((m.title.clone()).map(|t| (tr!("details-pane-title"), t)));
            rows.extend((m.artist.clone()).map(|a| (tr!("details-pane-artist"), a)));
            rows.extend((m.album.clone()).map(|a| (tr!("details-pane-album"), a)));
            let track = m.track.map(|n| tr!("details-pane-track-value", track = n));
            rows.extend(track.map(|n| (tr!("details-pane-track"), n)));
            let length = m.length.map(reprisefs::media::clock);
            rows.extend(length.map(|l| (tr!("details-pane-length"), l)));
            rows.extend((m.taken).map(|t| (tr!("details-pane-date-taken"), when(t))));
            rows.extend((m.camera.clone()).map(|c| (tr!("details-pane-camera"), c)));
        }
        if let Some(t) = &it.trashed {
            if let Some(dir) = t.original.parent() {
                rows.push((
                    tr!("details-pane-original-location"),
                    crate::place::shown(dir),
                ));
            }
            if let Some(secs) = t.deleted {
                rows.push((tr!("details-pane-date-deleted"), when(secs)));
            }
        }
        match self
            .spaces
            .read
            .get(&it.path)
            .filter(|_| it.drive.is_some())
        {
            Some(&(total, free)) => {
                rows.push((tr!("details-pane-space-free"), short_size_floor(free)));
                rows.push((tr!("details-pane-total-size"), short_size(total)));
            }
            None => {
                if let Some(secs) = it.modified.filter(|_| it.drive.is_none()) {
                    rows.push((tr!("details-pane-date-modified"), when(secs)));
                }
                if crate::place::sized(it) && it.drive.is_none() {
                    rows.push((tr!("details-pane-size"), short_size(it.size)));
                }
            }
        }
        if let Some(&(w, h)) = self.image_dims.get(&it.path) {
            let size = tr!("details-pane-dimensions-value", w = w, h = h);
            rows.push((tr!("details-pane-dimensions"), size));
        }
        Facts {
            icon: None,
            title: it.label().to_string(),
            subtitle: it.kind.clone(),
            rows,
        }
    }

    /// What was read of `it`, its Title from Properties before the one in a song's tags.
    pub(crate) fn shown_media(&self, it: &Item) -> Option<reprisefs::media::Media> {
        let media = self.media.of(it).cloned();
        match self.titles.get(&it.path) {
            Some(title) => Some(reprisefs::media::Media {
                title: Some(title.clone()),
                ..media.unwrap_or_default()
            }),
            None => media,
        }
    }

    /// The listed file's thumbnail fitted to the pane, once one has arrived.
    fn entry_picture(&self, i: usize, u: TextUnits) -> Option<Canvas> {
        let thumb = self.sv.entries.get(i)?.thumb.as_ref()?;
        (!self.items[i].is_folder()).then(|| detailspane::fit_picture(thumb, u))
    }

    /// Asks for the one selected file's thumbnail when it has none at `scale`, in a view that
    /// draws no thumbnails (Thumbnails asks for those near the view). A new selection drops the
    /// last one's request and thumbnail, so arrowing down a folder decodes only where it stops.
    fn request_selected_thumb(&mut self, scale: i32) {
        self.fit_thumbs();
        if self.sv.mode.frames() {
            return;
        }
        let mut chosen = self.sv.selection.set.iter().copied();
        let lone = match (chosen.next(), chosen.next()) {
            (Some(i), None) => (self.items.get(i))
                .filter(|it| !it.is_folder() && it.thumbnailable())
                .filter(|_| !matches!(self.place, Place::Archive(..)))
                .map(|it| (i, it.path.clone())),
            _ => None,
        };
        let path = lone.as_ref().map(|(_, p)| p);
        if self.selected_thumb.as_ref() != path {
            if let Some(old) = self.selected_thumb.take() {
                if let Some(e) =
                    (self.item_index.get(&old)).and_then(|&j| self.sv.entries.get_mut(j))
                {
                    e.thumb = None;
                }
                self.thumbs.retain(|p, _| p != old);
            }
            self.selected_thumb = path.cloned();
        }
        let Some((i, path)) = lone else {
            return;
        };
        let worn = self.sv.entries.get(i).and_then(|e| e.thumb.as_ref());
        if worn.is_none_or(|t| t.scale() != scale) {
            self.thumbs.request(path, self.generation, scale);
        }
    }

    /// The listed entry's large icon, or its smaller ones until that is read.
    fn entry_icon(&self, i: usize) -> Option<Canvas> {
        let e = self.sv.entries.get(i)?;
        let icon = (e.icon48.as_ref())
            .or(e.icon32.as_ref())
            .or(e.icon.as_ref())?;
        let mut icon = (**icon).clone();
        if e.broken {
            reprisekit::art::brokenmark::put_on(&mut icon);
        }
        Some(icon)
    }
}

#[cfg(test)]
mod tests {
    use crate::place::Place;
    use crate::tests::{test_ctx, test_explorer};
    use reprisefs::listing::Item;
    use reprisefs::places::DriveKind;
    use reprisekit::controls::detailspane;
    use reprisekit::controls::treeview::Style;
    use reprisekit::interface::Interface;
    use reprisekit::interfaces::theme_for;
    use std::path::PathBuf;

    fn item(name: &str, is_dir: bool, size: u64, modified: Option<i64>) -> Item {
        Item {
            name: name.to_string(),
            path: PathBuf::from("/tmp").join(name),
            is_dir,
            is_link: false,
            broken_link: false,
            exec: false,
            program: None,
            hidden: false,
            size,
            modified,
            mime: None,
            kind: if is_dir {
                "File folder"
            } else {
                "Text Document"
            }
            .into(),
            describing: None,
            drive: None,
            mount_root: false,
            trashed: None,
            shortcut: None,
            takes_writes: false,
            has_password: false,
            allow_launching: false,
            changed: None,
            folder_sized: false,
        }
    }

    fn glass_ctx() -> repriseapp::Ctx {
        let mut ctx = test_ctx();
        ctx.theme = theme_for(Interface::Glass);
        ctx
    }

    #[test]
    fn the_details_pane_shows_item_count_with_nothing_selected() {
        let mut ctx = test_ctx();
        let dir = tempfile::tempdir().expect("a temp dir");
        let reports = dir.path().join("reports");
        std::fs::create_dir(&reports).expect("mkdir");
        let mut ex = test_explorer(Place::Folder(reports), &mut ctx);
        ex.items = vec![item("a.txt", false, 10, None), item("b", true, 0, None)];
        ex.sv.selection.set.clear();
        let f = ex.facts_for(&mut ctx.icons, ctx.theme.text);
        assert_eq!(f.title, "reports");
        assert_eq!(f.subtitle, "2 items");
        assert!(f.rows.is_empty(), "no free space read yet: {:?}", f.rows);
    }

    #[test]
    fn the_details_pane_shows_size_and_dates_for_one_file() {
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder("/tmp".into()), &mut ctx);
        ex.items = vec![item("notes.txt", false, 4300, Some(1_790_000_000))];
        ex.sv.selection.set_only(Some(0));
        let f = ex.facts_for(&mut ctx.icons, ctx.theme.text);
        assert_eq!(
            (f.title.as_str(), f.subtitle.as_str()),
            ("notes.txt", "Text Document")
        );
        let names: Vec<&str> = f.rows.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Date modified:", "Size:"]);
        assert_eq!(f.rows[1].1, reprisefs::props::short_size(4300));
        let when = reprisefs::props::format_pane_time(1_790_000_000, reprisefs::locale::is_12h());
        assert_eq!(f.rows[0].1, when);
    }

    #[test]
    fn a_probed_song_leads_with_its_title_artist_album_track_and_length() {
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder("/tmp".into()), &mut ctx);
        let song = item("a.ogg", false, 4300, Some(1_790_000_000));
        ex.media.put(
            &song,
            reprisefs::media::Media {
                length: Some(std::time::Duration::from_secs(3723)),
                title: Some("Song A".into()),
                artist: Some("The Band".into()),
                album: Some("First Light".into()),
                track: Some(3),
                ..Default::default()
            },
        );
        ex.items = vec![song];
        ex.sv.selection.set_only(Some(0));
        let f = ex.facts_for(&mut ctx.icons, ctx.theme.text);
        let rows: Vec<(&str, &str)> = (f.rows.iter())
            .map(|(n, v)| (n.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            rows[..5],
            [
                ("Title:", "Song A"),
                ("Artist:", "The Band"),
                ("Album:", "First Light"),
                ("Track:", "3"),
                ("Length:", "1:02:03")
            ]
        );
        assert_eq!(rows.len(), 7, "then the date and size: {rows:?}");
    }

    #[test]
    fn a_photo_shows_when_it_was_taken_and_its_camera_in_both_details_panes() {
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder("/tmp".into()), &mut ctx);
        let photo = item("a.jpg", false, 4300, Some(1_790_000_000));
        ex.media.put(
            &photo,
            reprisefs::media::Media {
                taken: Some(1_780_000_000),
                camera: Some("Canon EOS 5D".into()),
                ..Default::default()
            },
        );
        ex.items = vec![photo];
        ex.sv.selection.set_only(Some(0));
        let when = |t| reprisefs::props::format_pane_time(t, reprisefs::locale::is_12h());
        let f = ex.facts_for(&mut ctx.icons, ctx.theme.text);
        assert_eq!(
            f.rows[..3],
            [
                ("Date taken:".to_string(), when(1_780_000_000)),
                ("Camera:".to_string(), "Canon EOS 5D".to_string()),
                ("Date modified:".to_string(), when(1_790_000_000)),
            ]
        );
        ex.build_taskpane(&mut ctx);
        let shown = format!("{:?}", ex.taskpane.sections.last());
        for line in [
            format!("Date Taken: {}", when(1_780_000_000)),
            "Camera: Canon EOS 5D".to_string(),
        ] {
            assert!(shown.contains(&line), "{line}: {shown}");
        }
    }

    #[test]
    fn a_folder_shows_its_date_and_no_size() {
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder("/tmp".into()), &mut ctx);
        ex.items = vec![item("work", true, 4096, Some(1_790_000_000))];
        ex.sv.selection.set_only(Some(0));
        let f = ex.facts_for(&mut ctx.icons, ctx.theme.text);
        assert_eq!(f.subtitle, "File folder");
        let names: Vec<&str> = f.rows.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Date modified:"]);
    }

    #[test]
    fn a_drive_shows_free_space_in_the_details_pane() {
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Computer, &mut ctx);
        let mut disk = item("Data", true, 0, None);
        disk.drive = Some(DriveKind::Local);
        disk.kind = "Local Disk".into();
        ex.spaces
            .read
            .insert(disk.path.clone(), (500 << 30, 120 << 30));
        ex.items = vec![disk];
        ex.sv.selection.set_only(Some(0));
        let f = ex.facts_for(&mut ctx.icons, ctx.theme.text);
        let short = reprisefs::props::short_size;
        assert_eq!(
            f.rows,
            [
                ("Space free:".to_string(), short(120 << 30)),
                ("Total size:".to_string(), short(500 << 30)),
            ]
        );
    }

    #[test]
    fn several_selected_count_and_add_up_their_files() {
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder("/tmp".into()), &mut ctx);
        ex.items = vec![
            item("a.txt", false, 1000, None),
            item("b.txt", false, 2000, None),
            item("c", true, 4096, None),
        ];
        ex.sv.selection.set = [0, 1, 2].into();
        let f = ex.facts_for(&mut ctx.icons, ctx.theme.text);
        assert_eq!(f.title, "3 items selected");
        assert_eq!(
            f.rows,
            [("Size:".to_string(), reprisefs::props::short_size(3000))]
        );
    }

    #[test]
    fn several_selected_show_the_span_of_their_modified_dates() {
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder("/tmp".into()), &mut ctx);
        let (early, late) = (1_700_000_000, 1_710_000_000);
        ex.items = vec![
            item("a.txt", false, 1000, Some(late)),
            item("b.txt", false, 2000, None),
            item("c", true, 4096, Some(early)),
        ];
        let when = |secs| reprisefs::props::format_pane_time(secs, reprisefs::locale::is_12h());
        ex.sv.selection.set = [0, 1, 2].into();
        let f = ex.facts_for(&mut ctx.icons, ctx.theme.text);
        let span = format!("{} - {}", when(early), when(late));
        assert_eq!(f.rows[0], ("Date modified:".to_string(), span));

        ex.items[2].modified = Some(late);
        let f = ex.facts_for(&mut ctx.icons, ctx.theme.text);
        assert_eq!(f.rows[0].1, when(late), "one time reads once");
    }

    #[test]
    fn a_long_date_span_fits_the_glass_details_pane_beside_the_size() {
        let mut ctx = glass_ctx();
        ctx.size = (792, 573);
        let mut ex = test_explorer(Place::Folder("/tmp".into()), &mut ctx);
        // Two Wednesdays in September (UTC): the longest English weekday and month names.
        let (early, late) = (1_695_855_180, 1_727_301_600);
        ex.items = vec![
            item("a.txt", false, 1000, Some(early)),
            item("b.txt", false, 2000, Some(late)),
        ];
        ex.sv.selection.set = [0, 1].into();
        ex.details.set(ex.facts_for(&mut ctx.icons, ctx.theme.text));
        let r = ex
            .shell_layout(&ctx)
            .and_then(|sl| sl.details)
            .expect("pane");
        let px = ctx.theme.fonts.size_px;
        // The pane fits its columns in logical pixels at every output scale; draw gives text
        // set at a scaled size its slack, so this check covers 125% and 200% too.
        let lay = detailspane::layout(&ex.details, &ctx.text, px, r, &ctx.theme.controls());
        assert_eq!(lay.rows.len(), 2, "the date span and the size both show");
    }

    #[test]
    fn the_nav_pane_lists_favorites_computer_network_and_recycle_bin() {
        let mut ctx = glass_ctx();
        let mut ex = test_explorer(Place::Computer, &mut ctx);
        ex.build_tree(&mut ctx);
        assert_eq!(ex.tree.style, Style::Nav);
        let roots: Vec<String> = ex.tree.roots.iter().map(|n| n.label.clone()).collect();
        let named = |p: Place| ex.title_of(&p);
        assert_eq!(
            roots,
            [
                "Favorites".to_string(),
                named(Place::Home),
                named(Place::Computer),
                named(Place::network()),
                named(Place::RecycleBin),
            ]
        );
        let fav = &ex.tree.roots[0];
        assert!(fav.expanded && fav.children.iter().all(|n| !n.has_children));
        assert_eq!(fav.children[0].label, named(Place::Desktop));
        assert!(ex.tree.roots[2].has_children, "Computer opens");
        assert!(!ex.tree.roots[4].has_children, "the Recycle Bin does not");
        assert_eq!(ex.place_of(&[0]), None, "the heading goes nowhere");
    }

    #[test]
    fn the_current_place_is_selected_in_the_nav_pane() {
        let mut ctx = glass_ctx();
        let mut ex = test_explorer(Place::Computer, &mut ctx);
        ex.build_tree(&mut ctx);
        for (place, path) in [
            (Place::Computer, vec![2]),
            (Place::RecycleBin, vec![4]),
            (Place::Desktop, vec![0, 0]),
        ] {
            ex.tree_follow(&place, &mut ctx);
            assert_eq!(ex.tree.selected, Some(path), "{place:?}");
        }
        ex.tree_follow(&Place::Network("smb://host/".into()), &mut ctx);
        assert_eq!(ex.tree.selected, None, "a place with no node lights none");
    }

    #[test]
    fn the_expanders_fade_out_once_the_view_takes_the_keyboard() {
        let mut ctx = glass_ctx();
        let mut ex = test_explorer(Place::Computer, &mut ctx);
        ex.build_tree(&mut ctx);
        ex.focus = crate::Focus::Tree;
        assert_eq!(ex.nav_fade(), (false, true), "fading in");
        ex.focus = crate::Focus::View;
        assert!(ex.nav_fade().1, "fading out, the pointer elsewhere");
        ctx.theme = theme_for(Interface::Blue);
        ex.follow_scale(1, &mut ctx);
        assert_eq!(ex.nav_fade(), (false, false), "the Folders tree has none");
    }

    #[test]
    fn a_blink_leaves_the_expanders_fade_to_the_ticks() {
        use repriseapp::{Event, MAIN};
        let mut ctx = glass_ctx();
        let mut ex = test_explorer(Place::Computer, &mut ctx);
        ex.build_tree(&mut ctx);
        ex.focus = crate::Focus::Tree;
        ex.event(MAIN, Event::Tick, &mut ctx);
        let level = ex.tree.expanders.level();
        std::thread::sleep(std::time::Duration::from_millis(30));
        ex.event(MAIN, Event::Blink, &mut ctx);
        assert_eq!(ex.tree.expanders.level(), level);
        let ticked = ex.event(MAIN, Event::Tick, &mut ctx);
        let tree = ex.layout(&ctx).tree.expect("the navigation pane");
        assert!(
            !ticked.redraw && ticked.changed.contains(&tree),
            "it draws the tree alone"
        );
        assert!(ex.tree.expanders.level() > level);
    }

    #[test]
    fn a_switch_away_from_glass_brings_the_folders_tree_back() {
        let mut ctx = glass_ctx();
        let mut ex = test_explorer(Place::Computer, &mut ctx);
        ex.build_tree(&mut ctx);
        assert_eq!(ex.tree.style, Style::Nav);
        ctx.theme = theme_for(Interface::Blue);
        ex.follow_scale(1, &mut ctx);
        assert_eq!(ex.tree.style, Style::Explorer);
        assert_eq!(ex.tree.roots.len(), 1, "the Desktop");
        ctx.theme = theme_for(Interface::Glass);
        ex.follow_scale(1, &mut ctx);
        assert_eq!(ex.tree.style, Style::Nav);
        assert_eq!(ex.tree.selected, Some(vec![2]), "Computer picked again");
    }

    /// The window on `i16` in a temp folder under Glass, its navigation pane standing on it and
    /// no folder watch, so only what the window does itself reads the tree again.
    fn on_i16(ctx: &mut repriseapp::Ctx) -> (tempfile::TempDir, PathBuf, crate::Explorer) {
        let dir = (tempfile::Builder::new().prefix("nav"))
            .tempdir()
            .expect("a temp dir");
        let i16 = dir.path().join("i16");
        std::fs::create_dir(&i16).expect("mkdir");
        let mut ex = test_explorer(Place::Folder(i16.clone()), ctx);
        ex.watch = None;
        ex.build_tree(ctx);
        ex.show(Place::Folder(i16.clone()), ctx);
        let here = Place::Folder(i16.clone());
        crate::tests::wake_until(&mut ex, ctx, |ex| {
            ex.tree_path_of(&here).is_some() && ex.tree.selected == ex.tree_path_of(&here)
        });
        (dir, i16, ex)
    }

    /// A folder pinned from another window joins the Favorites: a pane scrolled past them keeps
    /// the row it showed at its top, and drops its hover and drop highlight.
    #[test]
    fn a_favorites_refill_keeps_the_nav_pane_on_the_rows_it_showed() {
        use reprisekit::controls::treeview;
        let mut ctx = glass_ctx().with_size((792, 320));
        let (dir, _, mut ex) = on_i16(&mut ctx);
        let file = dir.path().join("bookmarks");
        reprisefs::pins::edit_at(&file, |b| b.pin(dir.path())).expect("pin");
        let favorites = ex.tree.roots[0].children.len();
        let frame = ex.layout(&ctx).tree.expect("the nav pane");
        let px = ctx.theme.fonts.size_px;
        let tl = treeview::layout(&ex.tree, &ctx.text, px, frame, &ctx.theme.controls());
        ex.tree.top = favorites + 2;
        ex.tree.clamp_top(&tl);
        assert_eq!(
            ex.tree.top,
            favorites + 2,
            "the pane scrolls past the Favorites"
        );
        let shown = ex.tree.visible()[ex.tree.top].path.clone();
        (ex.tree.hot, ex.tree.drop_hilight) = (Some(ex.tree.top), Some(ex.tree.top));

        let pins = reprisefs::pins::Pins::start_at(file, || {});
        pins.wait_first(std::time::Duration::from_secs(5));
        ex.pins = Some(pins);
        ex.refill_favorites(&mut ctx);
        assert_eq!(ex.tree.roots[0].children.len(), favorites + 1);
        assert_eq!(ex.tree.visible()[ex.tree.top].path, shown);
        assert_eq!((ex.tree.hot, ex.tree.drop_hilight), (None, None));
    }

    /// The tree menu opened on a folder under Computer keeps to that node once the selection
    /// moved, not to the folder's Favorites row, which renames nothing.
    #[test]
    fn a_tree_menu_on_a_pinned_folder_keeps_to_its_node_over_its_favorites_row() {
        let mut ctx = glass_ctx();
        let (dir, i16, mut ex) = on_i16(&mut ctx);
        let file = dir.path().join("bookmarks");
        reprisefs::pins::edit_at(&file, |b| b.pin(&i16)).expect("pin");
        let (read, first) = std::sync::mpsc::channel();
        let pins = reprisefs::pins::Pins::start_at(file, move || {
            let _ = read.send(());
        });
        first
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the pins are read");
        ex.pins = Some(pins);
        ex.refill_favorites(&mut ctx);
        let node = ex.tree.selected.clone().expect("i16's node");
        assert!(node.len() > 2, "under Computer, not a Favorites row");
        ex.node_menu(&mut ctx);

        ex.tree.selected = Some(vec![1]);
        assert_eq!(ex.subject_node(), Some(node.clone()));
        assert!(ex.node_renames(&node));
        let row = (0..ex.tree.roots[0].children.len())
            .map(|i| vec![0, i])
            .find(|p| ex.place_of(p) == Some(Place::Folder(i16.clone())))
            .expect("i16's Favorites row");
        ex.tree.selected = Some(row);
        assert_eq!(
            ex.subject_node(),
            Some(node),
            "the node the menu opened on, not the Favorites row selected since"
        );
    }

    #[test]
    fn f5_reads_the_nav_panes_node_again() {
        let mut ctx = glass_ctx();
        let (_dir, i16, mut ex) = on_i16(&mut ctx);
        let made = Place::Folder(i16.join("made"));
        std::fs::create_dir(i16.join("made")).expect("a folder made outside");
        assert_eq!(ex.tree_path_of(&made), None);
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.tree_path_of(&made).is_some());
    }

    #[test]
    fn the_nav_pane_follows_into_a_folder_made_after_its_parent_was_read() {
        let mut ctx = glass_ctx();
        let (_dir, i16, mut ex) = on_i16(&mut ctx);
        let deep = i16.join("deep/er");
        std::fs::create_dir_all(&deep).expect("folders made outside");
        let there = Place::Folder(deep);
        ex.go(there.clone(), &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            ex.tree_path_of(&there).is_some() && ex.tree.selected == ex.tree_path_of(&there)
        });
        assert_eq!(ex.chasing, Some((there, None)), "chased once");
    }

    /// Wakes `ex` until its listing and its Folders node reads are in.
    fn settle(ex: &mut crate::Explorer, ctx: &mut repriseapp::Ctx) {
        crate::tests::wake_until(ex, ctx, |ex| ex.reading.is_none() && ex.filling.is_empty());
    }

    #[test]
    fn a_hidden_folder_is_not_chased_and_a_refresh_there_leaves_its_parent_unread() {
        let mut ctx = glass_ctx();
        let (_dir, i16, mut ex) = on_i16(&mut ctx);
        std::fs::create_dir(i16.join(".cache")).expect("mkdir");
        std::fs::create_dir(i16.join("late")).expect("mkdir");
        ex.go(Place::Folder(i16.join(".cache")), &mut ctx);
        settle(&mut ex, &mut ctx);
        assert_eq!(ex.chasing, None);
        ex.refresh(&mut ctx);
        settle(&mut ex, &mut ctx);
        let late = Place::Folder(i16.join("late"));
        assert_eq!(ex.tree_path_of(&late), None, "i16's node not read again");
    }

    #[test]
    fn opening_another_node_after_a_chase_keeps_the_tree_where_it_is() {
        let mut ctx = glass_ctx();
        let (_dir, i16, mut ex) = on_i16(&mut ctx);
        std::fs::create_dir_all(i16.join("other/sub")).expect("mkdir");
        std::fs::create_dir(i16.join("secret")).expect("mkdir");
        std::fs::write(i16.join(".hidden"), "secret\n").expect("write");
        let secret = Place::Folder(i16.join("secret"));
        ex.go(secret.clone(), &mut ctx);
        settle(&mut ex, &mut ctx);
        assert_eq!(ex.chasing, Some((secret, None)), "chased once");
        let other = ex.tree_path_of(&Place::Folder(i16.join("other")));
        let other = other.expect("i16 read again by the chase");
        ex.tree.selected = Some(other.clone());
        ex.tree.node_mut(&other).expect("the node").expanded = true;
        ex.fill_node(other.clone(), &mut ctx);
        settle(&mut ex, &mut ctx);
        assert!(
            ex.tree_path_of(&Place::Folder(i16.join("other/sub")))
                .is_some()
        );
        assert_eq!(
            ex.tree.selected,
            Some(other),
            "the tree stays on the opened node"
        );
    }
}
