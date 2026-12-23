//! The window's chrome: the toolbar and the address drop as built once, and the panels, tasks, latches
//! and greyed menu rows that every navigation and selection change move.

use crate::commands::{Command, Menu};
use crate::foldertree;
use crate::icons::chrome_icon_unread;
use crate::place::{Place, drive_mounts};
use crate::window::{self, Popup};
use crate::{Explorer, FOLDERS_ITEM};
use repriseapp::iconjobs::IconWaits;
use repriseapp::listjob::Job;
use repriseapp::{Ctx, Reply};
use reprisefs::listing::Item;
use reprisefs::netshare::Share;
use reprisefs::places::{Drive, DriveKind, Gadget};
use reprisekit::art::cmdglyph::{self, CmdGlyph};
use reprisekit::art::viewsicon;
use reprisekit::controls::addressbar::{self, AddressBar};
use reprisekit::controls::breadcrumb::Crumb;
use reprisekit::controls::combo::{self, ListItem};
use reprisekit::controls::commandbar::{self, Commandbar, Drop, RightItem};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::statusbar;
use reprisekit::controls::toolbar;
use reprisekit::icontheme::IconCache;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::tr;
use std::path::PathBuf;

/// A selected shortcut's path and its status text, or the read of it still out.
pub(crate) type LinkStatus = (PathBuf, Result<Option<String>, Job<Option<String>>>);

/// The icon names `place` wears, best first: a folder that is the root of one of `drives` by the
/// drive's kind, one among `specials` by its own, then the place's.
pub(crate) fn place_icons(
    place: &Place,
    drives: &[Drive],
    specials: &[(PathBuf, &'static str)],
) -> Vec<&'static str> {
    let mut names = Vec::new();
    if let Place::Folder(at) = place {
        names.extend((drives.iter().find(|d| d.mount == *at)).map(|d| d.kind().icon()));
        names.extend((specials.iter().find(|(d, _)| d == at)).map(|(_, n)| *n));
    }
    names.push(place.icon_name());
    names
}

impl Explorer {
    pub(crate) fn build_toolbar(&mut self, ctx: &mut Ctx) {
        let px = toolbar::big_icon(ctx.theme.text);
        let (waits, icons) = (&mut self.chrome_waits, &mut ctx.icons);
        let mut icon = |names: &[&str]| chrome_icon_unread(waits, icons, names, px);
        let (back, forward, up, folders) = (
            icon(&["go-previous"]),
            icon(&["go-next"]),
            icon(&["go-up"]),
            icon(&["folder"]),
        );
        // Few themes carry a view icon, so the drawn one stands in rather than the program icon.
        let scale = icons.scale();
        let views = (waits.first(icons, &["view-list"], px))
            .or_else(|| Some(viewsicon::draw24_grown(px, scale)));
        self.toolbar.items = vec![
            toolbar::Item::DropButton {
                id: toolbar::BACK,
                icon: back,
                label: Some(tr!("chrome-build-toolbar-back")),
                enabled: false,
            },
            toolbar::Item::DropButton {
                id: toolbar::FORWARD,
                icon: forward,
                label: Some(String::new()),
                enabled: false,
            },
            toolbar::Item::Button {
                id: toolbar::UP,
                icon: up,
                label: None,
                enabled: true,
            },
            toolbar::Item::Separator,
            toolbar::Item::Button {
                id: toolbar::FOLDERS,
                icon: folders,
                label: Some(tr!("chrome-build-toolbar-folders")),
                enabled: true,
            },
            toolbar::Item::Separator,
            toolbar::Item::DropButton {
                id: toolbar::VIEWS,
                icon: views,
                label: None,
                enabled: true,
            },
        ];
    }

    fn go_icon(&mut self, ctx: &mut Ctx) -> Option<Canvas> {
        let names = &["go-jump", "go-next"];
        let px = addressbar::go_icon_px(ctx.theme.text);
        chrome_icon_unread(&mut self.chrome_waits, &mut ctx.icons, names, px)
    }

    /// The address drop's places: the shell tree, one row a place, the Desktop's places in the Folders tree's order with the drives under Computer.
    /// The field names `self.place`, which a window still reading its first folder already holds.
    /// With `keep_typed` (the drives or shares changed under it), an edit made while the field has
    /// the keyboard stays ([`Explorer::address_edited`]).
    pub(crate) fn build_address(&mut self, ctx: &mut Ctx, keep_typed: bool) {
        let (rows, places, here) = self.address_rows(ctx);
        let go = self.go_icon(ctx);
        let old = std::mem::replace(&mut self.address, AddressBar::new(rows, here, go));
        self.address_places = places;
        self.address_rows_for = Some(self.place.clone());
        let icon = self.address_icon(ctx);
        let text = self.place.address_in(&self.shares.shares);
        let typed = self.address_edited(&old);
        if keep_typed && typed && self.focus == crate::Focus::Address {
            (self.address.combo.edit, self.address.combo.complete) =
                (old.combo.edit, old.combo.complete);
            self.address.combo.icon = icon.clone();
            self.sync_nav_place(&text, icon);
            self.sync_nav_row();
        } else {
            self.reset_address(&text, icon);
        }
    }

    /// The address drop's rows again, for a window gone to another place, unless the list is
    /// open: [`Explorer::sync_address_rows`] then refills them once it closes.
    pub(crate) fn refill_address_rows(&mut self, ctx: &mut Ctx) {
        if self.address.combo.open.is_some() {
            return;
        }
        let (rows, places, here) = self.address_rows(ctx);
        let combo = &mut self.address.combo;
        (combo.rows, combo.top, combo.selected) = (rows.len().max(1), 0, here);
        combo.items = rows;
        self.address_places = places;
        self.address_rows_for = Some(self.place.clone());
    }

    /// Refills the address drop's rows built for another place, once the list is closed: a
    /// place that landed while it was open. True when they changed.
    pub(crate) fn sync_address_rows(&mut self, ctx: &mut Ctx) -> bool {
        let stale = self.address_rows_for.as_ref() != Some(&self.place);
        if !stale || self.address.combo.open.is_some() {
            return false;
        }
        self.refill_address_rows(ctx);
        true
    }

    /// The address drop's rows, their places and the row of the place shown. The folders from the
    /// deepest place the list holds down to the place shown hang under that place's row.
    fn address_rows(&mut self, ctx: &mut Ctx) -> (Vec<ListItem>, Vec<Place>, usize) {
        let mut shell: Vec<(String, Place, i32, Vec<&'static str>)> = vec![(
            tr!("chrome-address-rows-desktop"),
            Place::Desktop,
            0,
            vec![Place::Desktop.icon_name()],
        )];
        for p in crate::place::desktop_places() {
            let computer = p == Place::Computer;
            let icon = p.icon_name();
            shell.push((p.title(), p, 1, vec![icon]));
            if computer {
                for d in &self.drives {
                    shell.push((
                        d.name(),
                        Place::Folder(d.mount.clone()),
                        2,
                        vec![d.kind().icon()],
                    ));
                }
                for sh in &self.shares.shares {
                    let kind = match sh.is_portable() {
                        true => DriveKind::Portable(Gadget::from_icon(&sh.icon)),
                        false => DriveKind::Network,
                    };
                    let place = Place::Folder(sh.path.clone());
                    shell.push((sh.name.clone(), place, 2, vec![kind.icon()]));
                }
            }
        }
        let chain = self.place.crumb_chain_in(&self.drive_mounts);
        let held = (chain.iter().enumerate().rev())
            .find_map(|(k, p)| Some((k, shell.iter().position(|row| row.1 == *p)?)));
        let here = match held {
            Some((k, at)) => {
                let indent = shell[at].2;
                let below: Vec<_> = (chain[k + 1..].iter().zip(1..))
                    .map(|(p, i)| (p.title(), p.clone(), indent + i, self.place_icon_names(p)))
                    .collect();
                let n = below.len();
                shell.splice(at + 1..at + 1, below);
                at + n
            }
            None => 0,
        };
        let mut rows = Vec::new();
        let mut places = Vec::new();
        let px = combo::row_icon_px(ctx.theme.text);
        for (text, place, indent, icons) in shell {
            let icon = self.chrome_waits.first(&mut ctx.icons, &icons, px);
            rows.push(ListItem::shell(text, icon, indent));
            places.push(place);
        }
        (rows, places, here)
    }

    /// The toolbar, address bar, Folders tree, status bar and task pane fetch their icons again
    /// from `ctx.icons`, now at another scale; what they show and their states stay.
    pub(crate) fn rescale_chrome(&mut self, ctx: &mut Ctx) {
        self.rewear_chrome(ctx);
        let world = self.tree_world();
        crate::foldertree::refetch_icons(
            &mut self.tree,
            &mut self.tree_places,
            &mut ctx.icons,
            &world.inputs(),
            (world.px, world.scale),
            &world.specials,
        );
        self.refill_tree_art(ctx);
    }

    /// New's rows fetch their icons, for the templates the last listing read.
    pub(crate) fn wear_new_icons(&mut self, ctx: &mut Ctx) {
        let px = crate::fileops::menu_icon_px(&ctx.theme);
        let names = reprisefs::templates::new_menu_icons(
            &self.templates,
            &|name| self.globs.mime_of_name(name),
            &|n| ctx.icons.has_unread(n),
        );
        let waits = &mut self.chrome_waits;
        self.new_icons = (names.iter())
            .map(|n| waits.first(&mut ctx.icons, &[n.as_deref()?], px))
            .collect();
    }

    /// The toolbar, address bar, status bar and task pane fetch their icons again: the names
    /// their stand-ins waited on landed.
    pub(crate) fn rewear_chrome(&mut self, ctx: &mut Ctx) {
        self.chrome_waits = IconWaits::default();
        self.build_toolbar(ctx);
        // Rows built for another place take their icons when they are refilled.
        if self.address_rows_for.as_ref() == Some(&self.place) {
            let (rows, ..) = self.address_rows(ctx);
            for (item, row) in self.address.combo.items.iter_mut().zip(rows) {
                item.icon = row.icon;
            }
        }
        self.address.combo.icon = self.address_icon(ctx);
        self.navrow.crumbs.edit.combo.icon = self.address.combo.icon.clone();
        self.address.go_icon = self.go_icon(ctx);
        let px = crate::fileops::menu_icon_px(&ctx.theme);
        self.favorite_icons = [&["folder"][..], &["folder-remote", "network-server"]]
            .map(|names| self.chrome_waits.first(&mut ctx.icons, names, px));
        self.special_icons = (self.specials.iter())
            .map(|&(_, name)| {
                (
                    name,
                    self.chrome_waits
                        .first(&mut ctx.icons, &[name, "folder"], px),
                )
            })
            .collect();
        self.wear_new_icons(ctx);
        self.wear_tab_icons(ctx);
        self.pane_key = None;
        self.refresh_chrome(ctx);
    }

    /// The status panels, task pane and toolbar's enabled states, which every navigation and selection
    /// change moves. Menus are not rebuilt here: every key and press syncs them before the bar can open.
    pub(crate) fn refresh_chrome(&mut self, ctx: &mut Ctx) {
        let chosen: Vec<usize> = self
            .sv
            .selection
            .set
            .iter()
            .copied()
            .filter(|&i| i < self.items.len())
            .collect();
        // With nothing selected the panels count the whole folder; with a selection they count it instead.
        let sized: Box<dyn Iterator<Item = &Item>> = if chosen.is_empty() {
            Box::new(self.items.iter())
        } else {
            Box::new(chosen.iter().filter_map(|&i| self.items.get(i)))
        };
        // Computer and a folder that did not list leave the size panel blank; a folder, a
        // compressed one included, prints its total, "0 bytes" included. Folders alone have none.
        let folder = self.place.path().is_some() || matches!(self.place, Place::Archive(..));
        let none = self.items.is_empty();
        let mut counted = sized.filter(|i| crate::place::sized(i)).peekable();
        let bytes: Option<u64> =
            (folder && self.unread.is_none() && (none || counted.peek().is_some()))
                .then(|| counted.map(|i| i.size).sum());
        let px = statusbar::icon_px(ctx.theme.text);
        let zone = self.chrome_waits.first(&mut ctx.icons, &["computer"], px);
        self.status.panels = window::status_panels(
            self.items.len(),
            chosen.len(),
            bytes,
            &tr!("chrome-refresh-chrome-computer"),
            zone,
        );
        if chosen.is_empty()
            && self.search.shown().is_none()
            && let Some(free) = (self.place.path()).and_then(|d| self.folder_free.of(&d))
        {
            self.status.panels[0].text = tr!(
                "status-objects-free",
                objects = self.items.len(),
                free = reprisefs::props::short_size_floor(free)
            );
        }
        if let Place::Archive(file, inner) = &self.place
            && chosen.is_empty()
            && self.search.shown().is_none()
        {
            let links = (self.archives).links_in(file, inner, self.folders.show_hidden);
            if links > 0 {
                self.status.panels[0].text = tr!(
                    "status-objects-links",
                    objects = self.items.len(),
                    links = links
                );
            }
        }
        if chosen.is_empty()
            && !self.items.is_empty()
            && self.search.shown().is_none()
            && !self.narrow.applied.is_empty()
            && crate::search::Search::searches(&self.place)
        {
            self.status.panels[0].text = tr!("status-narrowed", objects = self.items.len());
        }
        if let Some(why) = &self.unread {
            match why.missing_text() {
                Some(text) if chosen.is_empty() && !self.items.is_empty() => {
                    self.status.panels[0].text = text;
                }
                _ if self.items.is_empty() => self.status.panels[0].text.clear(),
                _ => {}
            }
        }
        if self.search.no_tool() {
            self.status.panels[0].text = reprisefs::search::no_tool();
        }
        if chosen.is_empty() && self.search.running() {
            self.status.panels[0].text = tr!("search-running");
        }
        // One item picked in the Recycle Bin says where it came from, a search hit the folder it is
        // in, one shortcut elsewhere where it points.
        if let [i] = chosen[..]
            && let Some(it) = self.items.get(i)
        {
            if self.place == Place::RecycleBin {
                self.status.panels[0].text =
                    window::bin_status_text(it, reprisefs::locale::is_12h());
            } else if let Some(text) = self.hit_folder(it) {
                self.status.panels[0].text = text;
            } else if (it.is_link || it.shortcut.is_some())
                && let Some(text) = self.link_status(it.path.clone(), ctx)
            {
                self.status.panels[0].text = text;
            }
        }
        let lone = match chosen[..] {
            [i] => self.items.get(i).map(|it| &it.path),
            _ => None,
        };
        self.start_menu_said = (self.start_menu_said.take()).filter(|(at, _)| Some(at) == lone);
        if let Some((_, text)) = &self.start_menu_said {
            self.status.panels[0].text.clone_from(text);
        }
        if let Some(text) = self.mounting_text() {
            self.status.panels[0].text = text;
        }

        let (back, fwd, up) = (
            self.can_back(),
            self.history.can_forward(),
            self.place.up_in(&self.drive_mounts).is_some(),
        );
        for (i, on) in [(0, back), (1, fwd), (2, up)] {
            match &mut self.toolbar.items[i] {
                toolbar::Item::Button { enabled, .. }
                | toolbar::Item::DropButton { enabled, .. } => *enabled = on,
                toolbar::Item::Separator => {}
            }
        }
        (
            self.navrow.buttons.can_back,
            self.navrow.buttons.can_forward,
        ) = (back, fwd);
        self.sync_details(ctx);
        self.cmdbar.pane_shown = self.settings.preview_pane;
        self.sync_pane(ctx);
        self.toolbar.latched = self.settings.folders.then_some(FOLDERS_ITEM);
        self.build_taskpane(ctx);
        let (items, acts) = commands_for(&self.bar_facts()).into_iter().unzip();
        self.cmdbar.set_left(items);
        self.cmdbar_acts = acts;
    }

    /// What the command bar offers commands for: the place and the selection.
    pub(crate) fn bar_facts(&self) -> BarFacts {
        let place = match &self.place {
            Place::Computer => BarPlace::Computer,
            Place::RecycleBin => BarPlace::RecycleBin(self.items.len()),
            Place::Network(_) => BarPlace::Network,
            Place::Archive(..) => BarPlace::Archive,
            _ => BarPlace::Folder,
        };
        let chosen: Vec<usize> = (self.sv.selection.set.iter())
            .copied()
            .filter(|&i| i < self.items.len())
            .collect();
        let picked = match chosen[..] {
            [] => Picked::Nothing,
            [i] if self.place == Place::Computer => Picked::Drive {
                eject: (self.ejectable(i) || self.share_selected(i))
                    .then(|| self.share_selected(i)),
            },
            [i] if self.items[i].is_folder() => Picked::Folder,
            [i] => Picked::File {
                image: self.selected_disk_image().is_some(),
                archive: self.extract_label().is_some(),
                print: self.offers_print(i),
            },
            _ => Picked::Several {
                archives: self.extract_label().is_some(),
                print: self.selection_prints(),
            },
        };
        BarFacts {
            place,
            picked,
            can_connect: self.shares.gio,
            can_extract: self.can_extract(),
            slide_show: self.pane_pictures().is_some_and(|p| p.any),
            play_all: self.pane_play().is_some_and(|m| m.any),
            play_selection: self.pane_play().is_some_and(|m| m.picked),
        }
    }

    /// A press on the command bar's `part`, or Enter or Down on it (`by_keyboard`), the bar lying
    /// over `bar`: a command runs, a drop or Organize opens its menu under it, » opens the folded
    /// commands, Views cycles or lists the modes. The help mark does nothing.
    pub fn command_bar_press(
        &mut self,
        part: commandbar::Hit,
        bar: Rect,
        by_keyboard: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        use commandbar::Hit;
        let l = self.cmdbar_layout(bar, ctx);
        let (menu, waits) = match part {
            Hit::Item(i) => match self.cmdbar_acts.get(i).cloned() {
                Some(BarAct { menu: Some(m), .. })
                    if self
                        .cmdbar
                        .left
                        .get(i)
                        .is_some_and(|it| it.drop == Drop::Menu) =>
                {
                    self.bar_menu(m, ctx)
                }
                Some(act) => return self.run(act.run, ctx),
                None => return Reply::none(),
            },
            Hit::ItemDrop(i) => match self.cmdbar_acts.get(i).and_then(|a| a.menu) {
                Some(m) => self.bar_menu(m, ctx),
                None => return Reply::none(),
            },
            Hit::More => {
                let mut m = Menu::default();
                for i in self.cmdbar.folded(&l) {
                    let (Some(item), Some(act)) =
                        (self.cmdbar.left.get(i), self.cmdbar_acts.get(i))
                    else {
                        continue;
                    };
                    let row = reprisekit::controls::menu::MenuItem::entry(item.label.as_str())
                        .enabled(item.enabled);
                    match (item.drop, act.menu) {
                        (Drop::Menu, Some(sub)) => m.sub(row, self.bar_menu(sub, ctx).0),
                        _ => m.row(row, act.run.clone()),
                    }
                }
                (m, IconWaits::default())
            }
            Hit::ViewsCycle => {
                return self.run(Command::Mode(crate::commands::next_mode(self.sv.mode)), ctx);
            }
            Hit::ViewsDrop => {
                let glyph = menu_glyph(ctx);
                let menu = crate::menus::views_menu(self.sv.mode, &glyph);
                (menu, IconWaits::default())
            }
            Hit::PreviewPane => {
                let part = crate::commands::LayoutPart::PreviewPane;
                return self.run(Command::ToggleLayout(part), ctx);
            }
            Hit::Help => return Reply::none(),
        };
        if menu.items().is_empty() {
            return Reply::none();
        }
        let Some(under) = part_rect(&l, part) else {
            return Reply::none();
        };
        let at = (under.x, under.bottom());
        let popup = Popup::new(at, menu, ctx, by_keyboard).waiting(waits);
        self.popup = Some(popup.for_bar(part));
        Reply::redraw()
    }

    /// `which` menu, and the row icons it waits on.
    fn bar_menu(&mut self, which: BarMenu, ctx: &mut Ctx) -> (Menu, IconWaits) {
        let mut waits = IconWaits::default();
        let menu = match which {
            BarMenu::Organize => {
                if self.focus == crate::Focus::Tree {
                    self.note_node_subject();
                }
                crate::menus::organize_menu(&self.bar_menu_state(), &menu_glyph(ctx))
            }
            BarMenu::OpenWith => match self.sv.selection.single() {
                Some(i) => crate::menus::open_with_items(&self.build_open_with(i, &mut waits, ctx)),
                None => Menu::default(),
            },
        };
        (menu, waits)
    }

    /// The command bar laid out over `rect`, as it is drawn.
    pub fn cmdbar_layout(&self, rect: Rect, ctx: &Ctx) -> commandbar::Layout {
        let t = &ctx.theme;
        commandbar::layout(
            &self.cmdbar,
            rect,
            &ctx.text,
            t.fonts.size_px,
            &t.controls(),
        )
    }

    /// Whether the toolbar's » shows held: while its menu is open.
    pub fn more_held(&self) -> bool {
        self.popup.as_ref().and_then(|p| p.from_tool) == Some(toolbar::Hit::More)
    }

    /// The bar as drawn: the part whose menu is open held, the keyboard's part only while the
    /// window holds the keyboard.
    pub fn cmdbar_shown(&self) -> Commandbar {
        Commandbar {
            pressed: (self.popup.as_ref())
                .and_then(|p| p.from_bar)
                .or(self.cmdbar.pressed),
            focus: self.cmdbar.focus.filter(|_| self.keyboard),
            ..self.cmdbar.clone()
        }
    }

    /// "In Folder: <dir>" for a search hit, which the status bar and infotip lead with: results
    /// from several folders can share a name.
    pub(crate) fn hit_folder(&self, it: &Item) -> Option<String> {
        self.search.shown()?;
        let dir = it.path.parent()?;
        Some(tr!("status-in-folder", dir = dir.display().to_string()))
    }

    /// Where the shortcut at `path` points, for the status bar, read on a listing thread. While a
    /// read is out, for any shortcut in the listing, no other starts: a folder of shortcuts on a
    /// dead mount holds one thread. [`Explorer::take_link_status`] takes the answer.
    fn link_status(&mut self, path: PathBuf, ctx: &Ctx) -> Option<String> {
        match &self.link_status {
            Some((at, Ok(text))) if *at == path => return text.clone(),
            Some((_, Err(_))) => return None,
            _ => {}
        }
        let (at, globs) = (path.clone(), self.globs.clone());
        let read = self.read_job(ctx, move || {
            // The status names where a link points, not its target's type.
            let l = reprisefs::launcher::Launcher::at_typed(&at, &globs, |_, _, _| String::new())?;
            window::shortcut_status_text(&l, &at)
        });
        let text = read.as_ref().ok().cloned().flatten();
        self.link_status = Some((path, read));
        text
    }

    /// A shortcut's status read that answered late puts its text up; true when it did.
    pub(crate) fn take_link_status(&mut self, ctx: &mut Ctx) -> bool {
        let Some((at, Err(job))) = &self.link_status else {
            return false;
        };
        let Some(text) = job.take() else {
            return false;
        };
        self.link_status = Some((at.clone(), Ok(text)));
        self.refresh_chrome(ctx);
        true
    }
}

/// The places a breadcrumb walks down to `place`, given the mount points Computer lists, from the
/// nearest named root: Home for a folder under it (Documents too), the Desktop folder for one
/// under it, else Computer and then the drive or share. A place with no path is its one shell
/// place, a server under Network. Reads nothing from disk but the
/// note on the copy of a compressed folder opened from inside another.
pub(crate) fn crumb_places(place: &Place, mounts: &[PathBuf]) -> Vec<Place> {
    let mut chain = place.crumb_chain_in(mounts);
    if chain.len() > 1 && chain[0] == Place::Desktop {
        chain.remove(0);
    }
    chain
}

/// [`crumb_places`] as the breadcrumb's segments, beside the places: a drive by its name, a share
/// by its own, any other place by its title; each one's target the text [`Place::read_address`]
/// reads back as it.
pub(crate) fn crumbs_for(
    place: &Place,
    drives: &[Drive],
    shares: &[Share],
) -> (Vec<Crumb>, Vec<Place>) {
    let places = crumb_places(place, &drive_mounts(drives, shares));
    let crumbs = (places.iter())
        .map(|p| Crumb {
            label: crumb_label(p, drives, shares),
            target: crumb_target(p, shares),
        })
        .collect();
    (crumbs, places)
}

/// The one segment the crumbs show while a search under `place` runs or shows results, read as
/// the search's caption; its chevron lists `place`'s subfolders.
pub(crate) fn search_crumb(place: &Place, shares: &[Share]) -> Crumb {
    Crumb {
        label: tr!("search-caption", place = place.title_in(shares)),
        target: crumb_target(place, shares),
    }
}

fn crumb_label(p: &Place, drives: &[Drive], shares: &[Share]) -> String {
    match p {
        Place::Folder(at) => {
            (drives.iter().find(|d| d.mount == *at)).map_or_else(|| p.title_in(shares), Drive::name)
        }
        _ => p.title_in(shares),
    }
}

fn crumb_target(p: &Place, shares: &[Share]) -> String {
    match p {
        Place::Computer => "computer:///".to_string(),
        Place::RecycleBin => "trash:///".to_string(),
        _ if *p == Place::network() => "network:///".to_string(),
        Place::Home | Place::Desktop | Place::Documents => {
            (p.path()).map_or_else(|| p.address_in(shares), |d| d.display().to_string())
        }
        _ => p.address_in(shares),
    }
}

/// A breadcrumb chevron's menu whose subfolder read is still out ([`Explorer::open_crumb_menu`]).
pub(crate) struct CrumbMenu {
    /// The menu it opened with, which the answer replaces while it is still the one open.
    shown: Menu,
    at: (i32, i32),
    /// The next crumb's place, its row bold.
    current: Option<Place>,
    job: Job<Vec<(String, Place, foldertree::Own)>>,
}

/// A place menu's rows as they go to the popup: each row's icon names by its command, for the
/// icons that land after it opened ([`Popup::named`]), and the names still decoding.
struct Worn {
    menu: Menu,
    names: Vec<(Command, Vec<String>)>,
    waits: IconWaits,
}

impl Worn {
    fn new() -> Worn {
        Worn {
            menu: Menu::default(),
            names: Vec::new(),
            waits: IconWaits::default(),
        }
    }

    /// A row going to `place`, wearing the icon file `file` or else the first of `names` the
    /// theme carries.
    fn row(
        &mut self,
        item: MenuItem,
        cmd: Command,
        (file, names): (Option<&Canvas>, Vec<impl Into<String>>),
        icons: &mut IconCache,
        px: i32,
    ) {
        let names: Vec<String> = names.into_iter().map(Into::into).collect();
        let icon = match file {
            Some(c) => Some(c.clone()),
            None => {
                let n: Vec<&str> = names.iter().map(String::as_str).collect();
                self.waits.first(icons, &n, px)
            }
        };
        if file.is_none() {
            self.names.push((cmd.clone(), names));
        }
        self.menu.row(item.icon(icon), cmd);
    }

    fn popup(self, at: (i32, i32), ctx: &Ctx) -> Popup {
        Popup::new(at, self.menu, ctx, false).named(self.waits, self.names)
    }
}

impl Explorer {
    /// [`place_icons`] by the drives and special folders read.
    pub(crate) fn place_icon_names(&self, place: &Place) -> Vec<&'static str> {
        place_icons(place, &self.drives, &self.specials)
    }

    /// The address bar's icon for the place shown, a blank stand-in noted in
    /// [`Explorer::chrome_waits`] while it decodes.
    pub(crate) fn address_icon(&mut self, ctx: &mut Ctx) -> Option<Canvas> {
        let names = self.place_icon_names(&self.place);
        self.place_icon = (names.iter().copied())
            .find(|n| ctx.icons.has_unread(n))
            .unwrap_or(self.place.icon_name());
        let px = addressbar::field_icon_px(ctx.theme.text);
        self.chrome_waits.first(&mut ctx.icons, &names, px)
    }

    /// The chevron menu: a row per subfolder wearing its own icon, `current` bold; one greyed row
    /// when there are none.
    fn crumb_menu(
        &self,
        rows: &[(String, Place, foldertree::Own)],
        current: Option<&Place>,
        ctx: &mut Ctx,
    ) -> Worn {
        let px = crate::fileops::menu_icon_px(&ctx.theme);
        let mut m = Worn::new();
        for (name, place, own) in rows {
            let item = MenuItem::entry(name.clone()).bold(current == Some(place));
            let mut names: Vec<String> =
                (self.place_icon_names(place).into_iter().map(str::to_string)).collect();
            let file = match own {
                foldertree::Own::File(art) => art.as_ref(),
                foldertree::Own::Named(own) => {
                    names.splice(0..0, own.iter().cloned());
                    None
                }
                foldertree::Own::None | foldertree::Own::Mount | foldertree::Own::Unread => None,
            };
            m.row(
                item,
                Command::GoTo(place.clone()),
                (file, names),
                &mut ctx.icons,
                px,
            );
        }
        if rows.is_empty() {
            let empty = MenuItem::entry(tr!("chrome-crumb-menu-empty")).enabled(false);
            m.menu.row(empty, Command::Nothing);
        }
        m
    }

    /// The « menu: the crumbs folded into it, nearest first, then the navigation pane's places
    /// (Home, Computer, Network, the Recycle Bin), the one the location lies under bold; each row
    /// going to its place and wearing its icon.
    pub(crate) fn folded_crumbs_menu(
        &self,
        folded: usize,
        at: (i32, i32),
        ctx: &mut Ctx,
    ) -> Option<Popup> {
        let places = crumb_places(&self.place, &self.drive_mounts);
        let px = crate::fileops::menu_icon_px(&ctx.theme);
        let mut m = Worn::new();
        let n = folded
            .min(self.navrow.crumbs.crumbs.len())
            .min(places.len());
        for (c, place) in self.navrow.crumbs.crumbs[..n].iter().zip(&places).rev() {
            let names = self.place_icon_names(place);
            let item = MenuItem::entry(c.label.clone());
            m.row(
                item,
                Command::Navigate(c.target.clone()),
                (None, names),
                &mut ctx.icons,
                px,
            );
        }
        if n == 0 {
            return None;
        }
        m.menu.sep();
        let root = places.first();
        for (label, place) in self.nav_places().1 {
            let names = self.place_icon_names(&place);
            let item = MenuItem::entry(label).bold(root == Some(&place));
            m.row(
                item,
                Command::GoTo(place),
                (None, names),
                &mut ctx.icons,
                px,
            );
        }
        Some(m.popup(at, ctx))
    }

    /// Opens the menu of crumb `i`'s subfolders at `at`; a search's one crumb lists the searched
    /// folder's. The listing thread reads them with their own icons, as it reads the view; the
    /// menu opens with them when the read answers within [`crate::LIST_WAIT`], else empty, taking
    /// them when it answers ([`Explorer::land_crumb_menu`]).
    pub(crate) fn open_crumb_menu(&mut self, i: usize, at: (i32, i32), ctx: &mut Ctx) -> Reply {
        let (place, current) = match &self.search_crumb {
            Some(searched) => (searched.clone(), None),
            None => {
                let places = crumb_places(&self.place, &self.drive_mounts);
                let Some(place) = places.get(i).cloned() else {
                    return Reply::none();
                };
                (place, places.get(i + 1).cloned())
            }
        };
        let world = foldertree::World {
            px: crate::fileops::menu_icon_px(&ctx.theme),
            scale: ctx.icons.scale(),
            ..self.tree_world()
        };
        let read = move || foldertree::subfolders_worn(&place, &world);
        self.crumb_menu = None;
        let menu = match self.read_job(ctx, read) {
            Ok(rows) => self.crumb_menu(&rows, current.as_ref(), ctx),
            Err(job) => {
                let shown = self.crumb_menu(&[], None, ctx);
                self.crumb_menu = Some(CrumbMenu {
                    shown: shown.menu.clone(),
                    at,
                    current,
                    job,
                });
                shown
            }
        };
        self.popup = Some(menu.popup(at, ctx));
        Reply::redraw()
    }

    /// A chevron menu's late read answered: the menu takes its rows if it is still the one open.
    /// True when it did.
    pub(crate) fn land_crumb_menu(&mut self, ctx: &mut Ctx) -> bool {
        let Some(rows) = self.crumb_menu.as_ref().and_then(|m| m.job.take()) else {
            return false;
        };
        let Some(m) = self.crumb_menu.take() else {
            return false;
        };
        if !self.popup.as_ref().is_some_and(|p| *p.menu() == m.shown) {
            return false;
        }
        let menu = self.crumb_menu(&rows, m.current.as_ref(), ctx);
        self.popup = Some(menu.popup(m.at, ctx));
        true
    }
}

/// A command's glyph at the menus' icon size and the window's scale.
pub(crate) fn menu_glyph(ctx: &Ctx) -> impl Fn(CmdGlyph) -> Option<Canvas> + use<> {
    let (px, scale) = (crate::fileops::menu_icon_px(&ctx.theme), ctx.icons.scale());
    move |g| Some(cmdglyph::canvas(g, px, scale))
}

/// Where `part` lies in `l`.
fn part_rect(l: &commandbar::Layout, part: commandbar::Hit) -> Option<Rect> {
    use commandbar::Hit;
    match part {
        Hit::Item(i) => l.items.get(i).map(|s| s.main),
        Hit::ItemDrop(i) => l.items.get(i).and_then(|s| s.drop),
        Hit::More => l.more,
        Hit::ViewsCycle => l.views.map(|v| v.0),
        Hit::ViewsDrop => l.views.map(|v| v.1),
        Hit::PreviewPane => l.pane,
        Hit::Help => l.help,
    }
}

/// The command bar with no commands yet: Views and the help mark at its right end.
pub(crate) fn command_bar() -> Commandbar {
    Commandbar {
        right: vec![RightItem::Views, RightItem::PreviewPane, RightItem::Help],
        ..Commandbar::default()
    }
}

/// Where the window is, as the command bar sees it; the Recycle Bin with how many items it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarPlace {
    Folder,
    Computer,
    RecycleBin(usize),
    Network,
    Archive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Picked {
    Nothing,
    Folder,
    File {
        image: bool,
        archive: bool,
        print: bool,
    },
    Several {
        archives: bool,
        print: bool,
    },
    /// One of Computer's rows; `eject` when it can be ejected, true for a network share.
    Drive {
        eject: Option<bool>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BarFacts {
    pub place: BarPlace,
    pub picked: Picked,
    pub can_connect: bool,
    /// The programs that extract it are installed ([`Explorer::can_extract`]): Extract all files.
    pub can_extract: bool,
    /// A pictures folder holding a picture ([`crate::pane::Pictures::any`]): Slide show.
    pub slide_show: bool,
    /// A music or videos folder holding a file to play ([`crate::pane::PlayTasks::any`]): Play
    /// all.
    pub play_all: bool,
    /// Two or more of them picked ([`crate::pane::PlayTasks::picked`]): Play selection.
    pub play_selection: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarMenu {
    Organize,
    OpenWith,
}

/// A command bar command: what its label runs, and the menu its drop (or a [`Drop::Menu`] command
/// itself) opens.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BarAct {
    pub run: Command,
    pub menu: Option<BarMenu>,
}

type Row = (String, Command, Drop, Option<BarMenu>);

fn plain(label: String, run: Command) -> Row {
    (label, run, Drop::None, None)
}

/// The command bar's commands for `f`, Organize first, each with what it does. A writable folder
/// ends on New folder, whose drop holds the File menu's New rows.
pub(crate) fn commands_for(f: &BarFacts) -> Vec<(commandbar::Item, BarAct)> {
    let mut rows: Vec<Row> = vec![(
        tr!("commandbar-organize"),
        Command::Nothing,
        Drop::Menu,
        Some(BarMenu::Organize),
    )];
    let connect = || {
        plain(
            tr!("commandbar-connect-to-server"),
            Command::ConnectToServer,
        )
    };
    let extract = |rows: &mut Vec<Row>| {
        if f.can_extract {
            rows.push(plain(tr!("commandbar-extract-all"), Command::ExtractAll));
        }
    };
    match (f.place, f.picked) {
        (BarPlace::RecycleBin(0), Picked::Nothing) => {}
        (BarPlace::RecycleBin(_), Picked::Nothing) => {
            rows.push(plain(
                tr!("commandbar-empty-recycle-bin"),
                Command::EmptyRecycleBin,
            ));
            rows.push(plain(tr!("commandbar-restore-all-items"), Command::Restore));
        }
        (BarPlace::RecycleBin(_), Picked::Several { .. }) => rows.push(plain(
            tr!("commandbar-restore-the-selected-items"),
            Command::Restore,
        )),
        (BarPlace::RecycleBin(_), _) => {
            rows.push(plain(tr!("commandbar-restore-this-item"), Command::Restore))
        }
        (BarPlace::Archive, _) => extract(&mut rows),
        (BarPlace::Computer, picked) => {
            if let Picked::Drive { eject } = picked {
                rows.push(plain(tr!("commandbar-properties"), Command::Properties));
                match eject {
                    Some(true) => rows.push(plain(tr!("commandbar-disconnect"), Command::Eject)),
                    Some(false) => rows.push(plain(tr!("commandbar-eject"), Command::Eject)),
                    None => {}
                }
            }
            rows.push(plain(
                tr!("commandbar-system-properties"),
                Command::SystemInformation,
            ));
            if f.can_connect {
                rows.push(connect());
            }
            rows.push(plain(tr!("commandbar-open-settings"), Command::Settings));
        }
        (BarPlace::Network, _) => {
            if f.can_connect {
                rows.push(connect());
            }
        }
        (BarPlace::Folder, picked) => {
            match picked {
                Picked::File {
                    image,
                    archive,
                    print,
                } => {
                    rows.push((
                        tr!("commandbar-open"),
                        Command::Open,
                        Drop::Split,
                        Some(BarMenu::OpenWith),
                    ));
                    if print {
                        rows.push(plain(tr!("commandbar-print"), Command::Print));
                    }
                    if image {
                        rows.push(plain(tr!("commandbar-mount"), Command::MountImage));
                    }
                    if archive {
                        extract(&mut rows);
                    }
                }
                Picked::Folder => rows.push(plain(tr!("commandbar-open"), Command::Open)),
                Picked::Several { archives, print } => {
                    if print {
                        rows.push(plain(tr!("commandbar-print"), Command::Print));
                    }
                    if archives {
                        extract(&mut rows);
                    }
                }
                Picked::Nothing | Picked::Drive { .. } => {}
            }
            if f.slide_show {
                rows.push(plain(tr!("commandbar-slide-show"), Command::SlideShow));
            }
            if f.play_selection {
                rows.push(plain(
                    tr!("commandbar-play-selection"),
                    Command::PlaySelection,
                ));
            }
            if f.play_all {
                rows.push(plain(tr!("commandbar-play-all"), Command::PlayAll));
            }
            rows.push(plain(tr!("commandbar-new-folder"), Command::NewFolder));
        }
    }
    (rows.into_iter().enumerate())
        .map(|(i, (label, run, drop, menu))| {
            (
                commandbar::Item::new(label, i as u32).drop(drop),
                BarAct { run, menu },
            )
        })
        .collect()
}
