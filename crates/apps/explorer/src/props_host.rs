//! The Properties sheet's host half: what opens it, its window and events, and what OK and Apply
//! write.

use crate::Explorer;
use crate::acting::Action;
use crate::dialogs::{Dialog, SheetId};
use crate::props_dialog::{
    ADVANCED, AttrConfirm, BIN_SHEET_H, CHANGE, ICON_PX, PROPS, Props, READ_ONLY, RESTORE, SHEET_W,
    attr_form, attr_tree_picked, bin_facts, bin_page, folder_has_contents, general_page,
    rights_facts, rows, set_facts,
};
use repriseapp::iconjobs::IconWaits;
use repriseapp::{Child, Ctx, Event, Reply, WinId};
use reprisefs::deadline::Gate;
use reprisefs::media::Probe;
use reprisefs::props::{AttrMoves, Defaults, FileInfo, SetInfo};
use reprisefs::rights::Rights;
use reprisefs::undo::Undoable;
use reprisekit::controls::form::{self, Control};
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::controls::{filesheet, iconview};
use reprisekit::icontheme::IconCache;
use reprisekit::look::Paint;
use reprisekit::raster::Canvas;
use reprisekit::theme::TextUnits;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Set once the sheet that holds it closes, which stops the sheet's folder walk.
#[derive(Default)]
pub(crate) struct WalkStop(Arc<AtomicBool>);

impl WalkStop {
    pub(crate) fn flag(&self) -> Arc<AtomicBool> {
        self.0.clone()
    }
}

impl Drop for WalkStop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Explorer {
    /// File > Properties, Alt+Enter and the menus' Properties row: the sheet for the single
    /// selected entry, the combined sheet for several, or for the place itself with nothing
    /// selected (the Recycle Bin's is Recycle Bin Properties). A Desktop row alone opens its
    /// place's sheet; among other entries it is left out.
    pub fn properties(&mut self, ctx: &mut Ctx) -> Reply {
        self.app_index.ready();
        use crate::place::Place;
        self.note_sheet_error_read();
        let picked: Vec<usize> = self.picked().map(|(i, _)| i).collect();
        if picked.len() > 1 {
            return self.open_set_properties(ctx);
        }
        let chosen = picked.first().and_then(|&i| self.items.get(i));
        if self.place == Place::RecycleBin {
            return match chosen.cloned() {
                Some(it) => self.open_bin_item_properties(it, ctx),
                None => self.open_bin_props(ctx),
            };
        }
        if let Some(v) = self.selected_unmounted() {
            return self.open_volume_properties(v, ctx);
        }
        if let Some(it) = chosen.filter(|it| crate::place::on_disk(it)) {
            let (path, name) = (it.path.clone(), it.label().to_string());
            return self.open_properties(&path, &name, &name, ctx);
        }
        let place = match self.sv.selection.single().and_then(|i| self.shell_row(i)) {
            Some(Place::RecycleBin) => return self.open_bin_props(ctx),
            Some(row) => row,
            None if self.sv.selection.is_empty() => self.place.clone(),
            None => return Reply::none(),
        };
        self.place_properties(place, false, ctx)
    }

    /// `place`'s own sheet, on its Customize page when `customize`; none for a place without one.
    pub(crate) fn place_properties(
        &mut self,
        place: crate::place::Place,
        customize: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        self.app_index.ready();
        self.note_sheet_error_read();
        let shares = self.shares.shares.clone();
        let (apps, globs) = (self.app_index.clone(), self.globs.clone());
        let defaults = self.sheet_defaults(ctx);
        let (scale, u) = (ctx.icons.scale(), ctx.forms().text);
        let work = move |_: &Gate| {
            let (path, name, title) = place_sheet_of(&place, &shares)?;
            let glanced = glance(&path, &name, &apps, &globs, defaults.as_deref(), scale, u);
            Some((glanced.map(|g| Glanced { customize, ..g }), name, title))
        };
        self.act(
            ctx,
            Action::reads(tr!("props-properties-properties")),
            work,
            |ex, read, ctx| match read {
                Some((glanced, name, title)) => ex.glanced(glanced, &name, &title, ctx),
                None => Reply::none(),
            },
        )
    }

    /// Another sheet asked for: the sheet's error up has been read, and leaves with the sheet if
    /// the new one replaces it ([`Explorer::build_due`]).
    fn note_sheet_error_read(&mut self) {
        if let Some(Dialog::Message {
            sheet: Some(s),
            read,
            ..
        }) = self.dialogs.up_mut()
            && s.win == PROPS
        {
            *read = true;
        }
    }

    /// The default programs a sheet's Opens with names: [`Explorer::defaults`] once a read of the
    /// lists has landed, else None, which leaves the row blank.
    fn sheet_defaults(&mut self, ctx: &Ctx) -> Option<Arc<Defaults>> {
        let read = self.defaults(ctx);
        self.defaults_landed.then_some(read)
    }

    /// Names the open sheet's blank Opens with once the first read of the lists lands.
    pub(crate) fn land_sheet_defaults(&mut self, ctx: &mut Ctx) {
        let blank = (self.props.as_ref())
            .filter(|p| self.defaults_read.is_some() && p.info.opens_with.as_deref() == Some(""))
            .map(|p| (p.id(), p.info.path.clone()));
        let Some((sheet, path)) = blank else {
            return;
        };
        self.defaults(ctx);
        if !self.defaults_landed {
            return;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let app = match name.and_then(|n| self.globs.mime_of_name(&n)) {
            Some(mime) => self.defaults.default_app(&mime, &self.app_index),
            None => (reprisefs::apps::ending_type(&path))
                .and_then(|kept| self.defaults.own_default_app(&kept, &self.app_index)),
        };
        let Some(app) = app.map(|i| self.app_index[i].clone()) else {
            return;
        };
        if let Some(p) = self.props.as_mut() {
            p.info.opens_with = Some(app.name.clone());
        }
        self.props_set_opens_with(sheet, app.name, app.icon, ctx);
    }

    /// The path, the sheet field's name and the caption's name for the current place's own sheet,
    /// or `None` where there is no sheet ([`place_sheet_of`]).
    #[cfg(test)]
    pub(crate) fn place_sheet(&self) -> Option<(PathBuf, String, String)> {
        place_sheet_of(&self.place, &self.shares.shares)
    }

    /// The sheet for `path`, its field showing `name` and its caption `title`, once a listing
    /// thread has read it.
    pub(crate) fn open_properties(
        &mut self,
        path: &Path,
        name: &str,
        title: &str,
        ctx: &mut Ctx,
    ) -> Reply {
        self.app_index.ready();
        self.note_sheet_error_read();
        let (path, name, title) = (path.to_path_buf(), name.to_string(), title.to_string());
        let (apps, globs) = (self.app_index.clone(), self.globs.clone());
        let defaults = self.sheet_defaults(ctx);
        let read = name.clone();
        let (scale, u) = (ctx.icons.scale(), ctx.forms().text);
        let work =
            move |_: &Gate| glance(&path, &read, &apps, &globs, defaults.as_deref(), scale, u);
        self.act(
            ctx,
            Action::reads(tr!("props-open-properties-properties")),
            work,
            move |ex, glanced, ctx| ex.glanced(glanced, &name, &title, ctx),
        )
    }

    /// The sheet of Computer's unmounted volume `v`, from what UDisks2 knows of it: nothing is
    /// read off its device.
    pub(crate) fn open_volume_properties(
        &mut self,
        v: reprisefs::udisks::Volume,
        ctx: &mut Ctx,
    ) -> Reply {
        self.open_sheet(SheetRead::Volume(v), ctx)
    }

    /// `--properties PATH`'s sheet, for a path no listing shows: its name, a launcher's or a
    /// Start menu entry's own included, is read with the rest of the sheet.
    pub(crate) fn open_path_properties(&mut self, path: &Path, ctx: &mut Ctx) -> Reply {
        self.app_index.ready();
        let path = path.to_path_buf();
        let (apps, globs) = (self.app_index.clone(), self.globs.clone());
        let defaults = self.sheet_defaults(ctx);
        let (scale, u) = (ctx.icons.scale(), ctx.forms().text);
        let work = move |_: &Gate| {
            let name = match menu_entry(&path, &apps) {
                Some(e) => e.name.clone(),
                None => reprisefs::listing::label_at(&path),
            };
            (
                glance(&path, &name, &apps, &globs, defaults.as_deref(), scale, u),
                name,
            )
        };
        self.act(
            ctx,
            Action::reads(tr!("props-open-path-properties-properties")),
            work,
            |ex, (glanced, name), ctx| ex.glanced(glanced, &name, &name, ctx),
        )
    }

    /// `--properties PATH...`'s sheet: the combined sheet when two or more of `paths` read, else
    /// the first path's own.
    pub(crate) fn open_paths_properties(&mut self, paths: &[PathBuf], ctx: &mut Ctx) -> Reply {
        self.app_index.ready();
        let [first, ..] = paths else {
            return Reply::none();
        };
        if paths.len() == 1 {
            return self.open_path_properties(first, ctx);
        }
        let (paths, globs) = (paths.to_vec(), self.globs.clone());
        let (apps, defaults) = (self.app_index.clone(), self.sheet_defaults(ctx));
        let work = move |_: &Gate| {
            let chosen: Vec<(PathBuf, String)> = (paths.iter())
                .map(|p| {
                    let label = reprisefs::listing::label_at(p);
                    (p.clone(), label)
                })
                .collect();
            (
                glance_set_items(&chosen, &apps, &globs, defaults.as_deref()),
                paths,
            )
        };
        self.act(
            ctx,
            Action::reads(tr!("props-open-paths-properties-properties")),
            work,
            |ex, (items, paths), ctx| match items.first() {
                Some(first) if items.len() > 1 => {
                    let caption = set_caption(&first.name);
                    ex.open_sheet(SheetRead::Set(items, caption), ctx)
                }
                _ => ex.open_path_properties(&paths[0], ctx),
            },
        )
    }

    fn glanced(
        &mut self,
        glanced: std::io::Result<Glanced>,
        name: &str,
        title: &str,
        ctx: &mut Ctx,
    ) -> Reply {
        match glanced {
            Ok(g) => self.open_sheet(SheetRead::One(g, title.to_string()), ctx),
            Err(e) => {
                let text = tr!(
                    "props-glanced-cannot-show-the-properties-of-name",
                    name = name,
                    e = reprisekit::ioerr::why(&e)
                );
                self.message_box(&tr!("props-glanced-properties"), text, ctx)
            }
        }
    }

    fn open_bin_item_properties(&mut self, it: reprisefs::listing::Item, ctx: &mut Ctx) -> Reply {
        self.app_index.ready();
        let (path, name) = (it.path.clone(), it.label().to_string());
        let (apps, globs) = (self.app_index.clone(), self.globs.clone());
        let defaults = self.sheet_defaults(ctx);
        let (scale, u) = (ctx.icons.scale(), ctx.forms().text);
        let work =
            move |_: &Gate| glance(&path, &name, &apps, &globs, defaults.as_deref(), scale, u);
        self.act(
            ctx,
            Action::reads(tr!("props-open-bin-item-properties-properties")),
            work,
            move |ex, glanced, ctx| ex.bin_glanced(glanced, &it, ctx),
        )
    }

    fn bin_glanced(
        &mut self,
        glanced: std::io::Result<Glanced>,
        it: &reprisefs::listing::Item,
        ctx: &mut Ctx,
    ) -> Reply {
        match glanced {
            Ok(g) => self.open_sheet(SheetRead::Bin(g, it.clone()), ctx),
            Err(e) => {
                let text = tr!(
                    "props-bin-glanced-cannot-show",
                    name = it.label(),
                    e = reprisekit::ioerr::why(&e)
                );
                self.message_box(&tr!("props-bin-glanced-properties"), text, ctx)
            }
        }
    }

    /// Puts up the sheet `read` builds once every theme icon it wears is ready: till then it
    /// waits in `props_due` for them to land off the loop ([`repriseapp::iconjobs`]).
    fn open_sheet(&mut self, read: SheetRead, ctx: &mut Ctx) -> Reply {
        self.due_sheet(read, None, ctx)
    }

    /// The sheet of the folder `dir` as though drive `d` were read mounted there.
    #[cfg(test)]
    pub(crate) fn open_drive_sheet(
        &mut self,
        dir: &Path,
        d: reprisefs::places::Drive,
        ctx: &mut Ctx,
    ) -> Reply {
        let (apps, globs) = (self.app_index.clone(), self.globs.clone());
        let mut g =
            glance(dir, "", &apps, &globs, None, 1, TextUnits::ONE).expect("the folder read");
        g.drive = Some(d);
        self.open_sheet(SheetRead::One(g, String::new()), ctx)
    }

    /// The sheet of `path` that is up, read again as after a write.
    #[cfg(test)]
    pub(crate) fn read_sheet_again(&mut self, path: &Path, ctx: &mut Ctx) {
        let (apps, globs) = (self.app_index.clone(), self.globs.clone());
        let g = glance(path, "", &apps, &globs, None, 1, TextUnits::ONE).expect("the file read");
        let id = self.props.as_ref().expect("a sheet").id();
        let read = SheetRead::One(g, String::new());
        self.refresh_sheet(id, &[path.to_path_buf()], read, ctx);
    }

    /// [`Explorer::open_sheet`] for the sheet read again after a write for `was`
    /// ([`Explorer::sheet_showing`]): the boxes it raised stay up over it. The read is dropped
    /// once no such sheet is up, or while another file's sheet waits to replace it.
    fn refresh_sheet(
        &mut self,
        id: SheetId,
        was: &[PathBuf],
        read: SheetRead,
        ctx: &mut Ctx,
    ) -> Reply {
        let Some(id) = self.sheet_showing(id, was) else {
            return Reply::redraw_all();
        };
        if matches!(self.props_due, Some((_, _, None))) {
            return Reply::redraw_all();
        }
        self.due_sheet(read, Some(id.opened), ctx)
    }

    /// The sheet a write for `was` that sheet `id` asked for reads again: `id` while it is up,
    /// else a sheet opened since on the same `was`.
    fn sheet_showing(&self, id: SheetId, was: &[PathBuf]) -> Option<SheetId> {
        let p = self.props.as_ref()?;
        let shown = match &p.set {
            Some(set) => &set.paths[..],
            None => std::slice::from_ref(&p.info.path),
        };
        (self.sheet_up(id) || shown == was).then(|| p.id())
    }

    fn due_sheet(&mut self, read: SheetRead, refresh: Option<u64>, ctx: &mut Ctx) -> Reply {
        if let SheetRead::One(g, _) | SheetRead::Bin(g, _) = &read {
            ctx.icons.put_files_at(g.files.clone(), g.scale);
        }
        self.props_due = Some((read, IconWaits::default(), refresh));
        self.build_due(ctx)
    }

    /// The waiting sheet goes up if its icons are ready, and its folder walks start.
    fn build_due(&mut self, ctx: &mut Ctx) -> Reply {
        let Some((read, _, refresh)) = self.props_due.take() else {
            return Reply::none();
        };
        if refresh.is_some_and(|n| self.props.as_ref().map(|p| p.opened) != Some(n)) {
            return Reply::none();
        }
        let mut waits = IconWaits::default();
        let mut props = match &read {
            SheetRead::One(g, title) => Some(match &g.drive {
                Some(d) => self.build_drive_props(g, d, &mut waits, ctx),
                None => self.build_props(g, title.clone(), &mut waits, ctx),
            }),
            SheetRead::Bin(g, it) => Some(self.build_bin_props(g, it, &mut waits, ctx)),
            SheetRead::Volume(v) => Some(self.build_volume_props(v, &mut waits, ctx)),
            SheetRead::Set(items, caption) => {
                self.build_set_props(items, caption.clone(), &mut waits, ctx)
            }
        };
        if !waits.is_empty() {
            self.props_due = Some((read, waits, refresh));
            return Reply::none();
        }
        // The sheet this one replaces goes the one way a sheet goes, taking its boxes but for
        // the errors not read yet, which cover the folder window from now on.
        let reply = match self.props {
            Some(_) if refresh.is_none() => {
                for d in self.dialogs.iter_mut() {
                    if let Dialog::Message { sheet, read, .. } = d
                        && sheet.is_some_and(|s| s.win == PROPS)
                        && !*read
                    {
                        *sheet = None;
                    }
                }
                self.close_props(ctx)
            }
            _ => Reply::redraw_all(),
        };
        let rights = match &read {
            SheetRead::One(g, _) if g.drive.is_none() => g.info.rights.clone(),
            SheetRead::Set(..) => (props.as_ref()).and_then(|p| p.set.as_ref()?.rights.clone()),
            _ => None,
        };
        if let Some(p) = &mut props {
            p.opened = refresh.unwrap_or_else(|| self.next_sheet());
            // A sheet read again keeps the names it had.
            if let (Some(was), Some(rights), Some(_)) = (&mut self.props, &rights, refresh) {
                p.names = std::mem::take(&mut was.names);
                let facts = rights_facts(rights, &p.names);
                filesheet::fill_rights(p.general_mut(), &facts);
            }
            p.start_rights();
        }
        // A sheet read again stays on the tab it was on, found by its label.
        let was = (self.props.as_ref()).map(|p| &p.sheet.tabs.labels[p.sheet.tabs.open]);
        if let (Some(p), Some(was), Some(_)) = (&mut props, was, refresh)
            && let Some(i) = p.sheet.tabs.labels.iter().position(|l| l == was)
        {
            p.sheet.tabs.open = i;
        }
        self.props = props;
        self.land_type_reads(ctx);
        match (&read, self.props.as_ref().and_then(|p| p.set.clone())) {
            (SheetRead::Set(..), Some(set)) => self.walk_set_for_props(set, ctx),
            (SheetRead::One(g, _) | SheetRead::Bin(g, _), _) if g.drive.is_none() => {
                self.walk_for_props(&g.info, ctx)
            }
            _ => {}
        }
        if let Some(rights) = rights {
            self.name_rights(rights, ctx);
        }
        reply
    }

    /// Reads the names the sheet's `rights` rows still lack, each taking its number's place as it
    /// comes.
    fn name_rights(&mut self, rights: Rights, ctx: &mut Ctx) {
        /// A name not read by then stays a number.
        const WITHIN: Duration = Duration::from_secs(10);
        let Some(p) = self.props.as_ref() else {
            return;
        };
        let closed = p.walk.flag();
        let mut lacking = rights.accounts();
        lacking.retain(|a| !p.names.contains_key(a));
        for account in lacking {
            let (rights, closed) = (rights.clone(), closed.clone());
            self.spawn_read_job(ctx, move || {
                let name = reprisefs::rights::name_within(account, WITHIN, &closed);
                Box::new(move |ex: &mut Explorer, _: &mut Ctx| {
                    let up = (ex.props.as_mut()).filter(|_| !closed.load(Ordering::Relaxed));
                    let (Some(p), Some(name)) = (up, name) else {
                        return Reply::none();
                    };
                    p.names.insert(account, name);
                    let facts = rights_facts(&rights, &p.names);
                    filesheet::fill_rights(p.general_mut(), &facts);
                    Reply::redraw_all()
                })
            });
        }
    }

    /// A sheet waiting for its icons goes up once they landed.
    pub(crate) fn take_due_sheet(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let (_, waits, _) = self.props_due.as_ref()?;
        waits.landed(&mut ctx.icons).then(|| self.build_due(ctx))
    }

    fn build_bin_props(
        &self,
        g: &Glanced,
        it: &reprisefs::listing::Item,
        waits: &mut IconWaits,
        ctx: &mut Ctx,
    ) -> Props {
        let mut info = g.info.clone();
        let is_12h = reprisefs::locale::is_12h();
        let mut facts = bin_facts(&info, it.trashed.as_deref(), is_12h);
        // A bin file takes the type its listing read off its original name (`listing::read_bin`).
        let by_record = it.trashed.is_some() && !it.is_link && it.shortcut.is_none();
        let retyped;
        let sheet_icon = match &g.icon {
            SheetIcon::File(_) if by_record => {
                facts.type_name = it.kind.clone();
                retyped = SheetIcon::File(it.mime.clone());
                &retyped
            }
            icon => icon,
        };
        if by_record {
            (info.type_name, info.describing) = (facts.type_name.clone(), it.describing.clone());
        }
        let icon = props_icon(sheet_icon, ICON_PX, waits, ctx);
        let page = bin_page(&facts, it.label(), icon);
        let sheet = PropSheet::new(
            &[&tr!("props-build-bin-props-general")],
            vec![page],
            (SHEET_W, BIN_SHEET_H),
        );
        Props {
            opened_read_only: filesheet::read_only(&sheet.pages[0]),
            opened_name: String::new(),
            caption: it.label().to_string(),
            drive: None,
            relabel: None,
            volume: None,
            labelling: false,
            restore: Some(crate::fileops::BinItem {
                path: it.path.clone(),
                record: it.trashed.as_deref().cloned(),
            }),
            info,
            set: None,
            robots: None,
            adv: None,
            summary: None,
            own_icon: None,
            icon_chosen: None,
            picture_chosen: None,
            picks: Default::default(),
            checksums: Default::default(),
            walk: Default::default(),
            names: Default::default(),
            asked: Default::default(),
            opened: 0,
            sheet,
        }
    }

    /// A mounted drive's sheet ([`filesheet::drive_page`]): its space as the file system reports
    /// it, named as Computer's row names it. Only a label it can take changes.
    fn build_drive_props(
        &self,
        g: &Glanced,
        d: &reprisefs::places::Drive,
        waits: &mut IconWaits,
        ctx: &mut Ctx,
    ) -> Props {
        let d = &self.listed_drive(d);
        let names = [d.kind().icon(), "drive-harddisk"];
        let icon = waits.first(&mut ctx.icons, &names, ICON_PX);
        let name = d.name();
        let volume = crate::place::volume_at(&self.volumes, &d.mount).cloned();
        let relabel = volume.clone().filter(|v| self.labelable(v));
        let label = relabel.as_ref().map(crate::volumes::label_text);
        let facts = filesheet::DriveFacts {
            eject: (volume.as_ref())
                .is_some_and(|v| crate::place::eject_target_of(&self.volumes, v).is_some()),
            label: label.clone(),
            ..crate::props_dialog::drive_facts(d)
        };
        let page = filesheet::drive_page(&facts, &name, icon);
        let sheet = PropSheet::new(
            &[&tr!("props-drive-general")],
            vec![page],
            (SHEET_W, filesheet::DRIVE_SHEET_H),
        );
        Props {
            opened_read_only: filesheet::read_only(&sheet.pages[0]),
            opened_name: label.unwrap_or_default(),
            caption: name,
            restore: None,
            drive: Some(d.clone()),
            relabel,
            volume,
            labelling: false,
            info: g.info.clone(),
            set: None,
            robots: None,
            adv: None,
            summary: None,
            own_icon: None,
            icon_chosen: None,
            picture_chosen: None,
            picks: Default::default(),
            checksums: Default::default(),
            walk: Default::default(),
            names: Default::default(),
            asked: Default::default(),
            opened: 0,
            sheet,
        }
    }

    /// An unmounted volume's sheet: [`filesheet::drive_page`] from what UDisks2 knows of it,
    /// named as its row in Computer, with no space to show and so no pie.
    fn build_volume_props(
        &self,
        v: &reprisefs::udisks::Volume,
        waits: &mut IconWaits,
        ctx: &mut Ctx,
    ) -> Props {
        let row = crate::place::volume_item(&self.volumes, v);
        let kind = row.drive.unwrap_or(reprisefs::places::DriveKind::Removable);
        let icon = waits.first(&mut ctx.icons, &[kind.icon(), "drive-harddisk"], ICON_PX);
        let relabel = Some(v.clone()).filter(|v| self.labelable(v));
        let label = relabel.as_ref().map(crate::volumes::label_text);
        let facts = filesheet::DriveFacts {
            type_name: kind.label(),
            file_system: match v.locked() {
                true => tr!("props-volume-locked"),
                false => reprisefs::places::fs_name(&v.fs_type).to_string(),
            },
            capacity: match v.size {
                0 => String::new(),
                n => reprisefs::props::format_size(n),
            },
            device: v.device.clone(),
            eject: crate::place::eject_target_of(&self.volumes, v).is_some(),
            label: label.clone(),
            ..Default::default()
        };
        let page = filesheet::drive_page(&facts, &row.name, icon);
        let sheet = PropSheet::new(
            &[&tr!("props-drive-general")],
            vec![page],
            (SHEET_W, filesheet::DRIVE_SHEET_H),
        );
        Props {
            opened_read_only: filesheet::read_only(&sheet.pages[0]),
            opened_name: label.unwrap_or_default(),
            caption: row.name.clone(),
            restore: None,
            drive: None,
            relabel,
            volume: Some(v.clone()),
            labelling: false,
            info: FileInfo {
                name: row.name,
                path: PathBuf::from(&v.device),
                ..Default::default()
            },
            set: None,
            robots: None,
            adv: None,
            summary: None,
            own_icon: None,
            icon_chosen: None,
            picture_chosen: None,
            picks: Default::default(),
            checksums: Default::default(),
            walk: Default::default(),
            names: Default::default(),
            asked: Default::default(),
            opened: 0,
            sheet,
        }
    }

    /// Drive `d`, read at its mount, as the drive scan lists it there, with the space `d` read:
    /// the scan names a disk image by what UDisks2 knows of it and marks drives sharing a name.
    fn listed_drive(&self, d: &reprisefs::places::Drive) -> reprisefs::places::Drive {
        match self.drives.iter().find(|o| o.mount == d.mount) {
            Some(listed) => reprisefs::places::Drive {
                total: d.total,
                free: d.free,
                used: d.used,
                ..listed.clone()
            },
            None => d.clone(),
        }
    }

    fn walk_for_props(&mut self, info: &FileInfo, ctx: &mut Ctx) {
        let Some(stop) = self.props.as_ref().map(|p| p.walk.flag()) else {
            return;
        };
        if info.is_dir && info.contains.is_none() {
            let path = info.path.clone();
            self.spawn_read_job(ctx, move || {
                let totals = reprisefs::props::folder_totals_unless(&path, &stop);
                Box::new(move |ex: &mut Explorer, _: &mut Ctx| {
                    if let Some(p) = ex.props.as_mut()
                        && let Some(totals) = totals
                        && p.set.is_none()
                        && p.info.path == path
                        && p.info.contains.is_none()
                    {
                        p.set_totals(totals);
                    }
                    Reply::redraw_all()
                })
            });
        }
    }

    fn build_props(
        &self,
        glanced: &Glanced,
        title: String,
        waits: &mut IconWaits,
        ctx: &mut Ctx,
    ) -> Props {
        let info = glanced.info.clone();
        let rows = rows(&info, reprisefs::locale::is_12h());
        let u = ctx.forms().text;
        let icon = props_icon(&glanced.icon, u.icon(ICON_PX), waits, ctx);
        let mut icon = match info.is_shortcut {
            true => icon.map(iconview::with_shortcut_arrow),
            false => icon,
        };
        if let Some(c) = icon.as_mut().filter(|_| info.broken_link) {
            reprisekit::art::brokenmark::put_on(c);
        }
        let app_px = u.icon(filesheet::APP_ICON_PX);
        let app = (info.opens_with_icon.as_deref())
            .and_then(|n| waits.first(&mut ctx.icons, &[n], app_px));
        // The Hidden box stands for the leading dot, so the field leaves it out.
        let shown = filesheet::shown_name(&info.file_name(), &info.hidden_ext, info.hidden);
        let (page, height) = general_page(&rows, &shown, icon.clone(), app);
        let over = crate::props_dialog::over(&info);
        let mut sheet = self.tabbed_sheet(page, height, over, waits, ctx, |tab| {
            match (tab, &info.launcher) {
                (filesheet::Tab::Shortcut, Some(l)) => {
                    filesheet::shortcut_page(&shortcut_facts(&info, l), icon.clone())
                }
                (filesheet::Tab::WebDocument, Some(l)) => {
                    let facts = filesheet::WebFacts {
                        name: info.name.clone(),
                        url: l.target.clone(),
                    };
                    filesheet::web_page(&facts, icon.clone())
                }
                _ => {
                    let photo =
                        crate::props_dialog::photo_facts(&info, reprisefs::locale::is_12h());
                    filesheet::summary_page(info.summary.as_ref(), &photo)
                }
            }
        });
        if info.is_dir {
            let own = info.own_icon.as_deref();
            wear_folder_icon(
                &mut sheet,
                own.unwrap_or(filesheet::STANDARD_FOLDER_ICON),
                waits,
                ctx,
            );
        }
        let customize = (sheet.pages.iter())
            .position(|page| page.item(filesheet::CUSTOM_ICON).is_some())
            .filter(|_| glanced.customize);
        if let Some(k) = customize {
            sheet.open_tab(k);
        }
        let mut props = Props {
            opened_read_only: filesheet::read_only(&sheet.pages[0]),
            opened_name: shown,
            caption: title,
            restore: None,
            drive: None,
            relabel: None,
            volume: None,
            labelling: false,
            set: None,
            robots: filesheet::robots_states(info.robots.map(|r| r.map(Some))),
            adv: None,
            summary: info.summary.clone(),
            own_icon: match &info.launcher {
                Some(l) => l.icon.clone(),
                None => info.own_icon.clone(),
            },
            icon_chosen: None,
            picture_chosen: None,
            picks: Default::default(),
            checksums: Default::default(),
            walk: Default::default(),
            names: Default::default(),
            asked: Default::default(),
            opened: 0,
            info,
            sheet,
        };
        let own = props.info.own_picture.clone();
        crate::props_picture::load_picture(&mut props, own, ctx);
        crate::props_picture::show_picture_buttons(&mut props);
        props
    }

    /// Whether several items are picked where [`Explorer::open_set_properties`] has no sheet.
    pub(crate) fn no_set_sheet(&self) -> bool {
        use crate::place::Place;
        let bare = matches!(
            self.place,
            Place::Computer | Place::RecycleBin | Place::Network(_)
        );
        bare && self.picked().nth(1).is_some()
    }

    fn open_set_properties(&mut self, ctx: &mut Ctx) -> Reply {
        self.app_index.ready();
        if self.no_set_sheet() {
            return Reply::none();
        }
        let sel = &self.sv.selection;
        let first = sel.focus.filter(|&i| sel.is(i));
        let order = first
            .into_iter()
            .chain(sel.set.iter().copied().filter(|&i| Some(i) != first));
        let chosen: Vec<(PathBuf, String)> = order
            .filter(|&i| self.shell_row(i).is_none())
            .filter_map(|i| self.items.get(i))
            .map(|it| (it.path.clone(), it.label().to_string()))
            .collect();
        let (apps, globs) = (self.app_index.clone(), self.globs.clone());
        let defaults = self.sheet_defaults(ctx);
        let work = move |_: &Gate| glance_set_items(&chosen, &apps, &globs, defaults.as_deref());
        self.act(
            ctx,
            Action::reads(tr!("props-open-set-properties-properties")),
            work,
            |ex, items, ctx| {
                let Some(first) = items.first() else {
                    return Reply::none();
                };
                let caption = set_caption(&first.name);
                ex.open_sheet(SheetRead::Set(items, caption), ctx)
            },
        )
    }

    /// The combined sheet's walk of its folders' totals, while it is up.
    fn walk_set_for_props(&mut self, set: SetInfo, ctx: &mut Ctx) {
        let Some(stop) = self.props.as_ref().map(|p| p.walk.flag()) else {
            return;
        };
        if set.walking {
            let paths = set.paths;
            self.spawn_read_job(ctx, move || {
                let sum = reprisefs::props::set_totals_unless(&paths, &stop);
                Box::new(move |ex: &mut Explorer, _: &mut Ctx| {
                    if let Some(p) = ex.props.as_mut()
                        && let Some(sum) = sum
                        && p.set
                            .as_ref()
                            .is_some_and(|s| s.paths == paths && s.walking)
                    {
                        p.set_totals(sum);
                    }
                    Reply::redraw_all()
                })
            });
        }
    }

    fn build_set_props(
        &self,
        items: &[FileInfo],
        caption: String,
        waits: &mut IconWaits,
        ctx: &mut Ctx,
    ) -> Option<Props> {
        let set = reprisefs::props::glance_set(items);
        let info = items.first()?.clone();
        let icon = Some(filesheet::set_picture(ctx.icons.scale()));
        let facts = set_facts(&set);
        let (page, height) = general_page(&filesheet::set_rows(&facts), "", icon, None);
        let over = filesheet::Over::Set {
            document: set.has_document,
            shortcut: set.has_shortcut,
            program: set.has_program,
            folder: set.has_dir,
        };
        let mut sheet = self.tabbed_sheet(page, height, over, waits, ctx, |_| {
            filesheet::summary_page(None, &Default::default())
        });
        wear_folder_icon(&mut sheet, filesheet::STANDARD_FOLDER_ICON, waits, ctx);
        Some(Props {
            opened_read_only: facts.read_only,
            opened_name: String::new(),
            caption,
            restore: None,
            drive: None,
            relabel: None,
            volume: None,
            labelling: false,
            info,
            robots: filesheet::robots_states(set.robots),
            adv: None,
            summary: None,
            own_icon: None,
            icon_chosen: None,
            picture_chosen: None,
            picks: Default::default(),
            checksums: Default::default(),
            walk: Default::default(),
            names: Default::default(),
            asked: Default::default(),
            opened: 0,
            set: Some(set),
            sheet,
        })
    }

    fn tabbed_sheet(
        &self,
        general: form::Form,
        height: i32,
        over: filesheet::Over,
        waits: &mut IconWaits,
        ctx: &mut Ctx,
        own: impl FnMut(filesheet::Tab) -> form::Form,
    ) -> PropSheet {
        let tabs = filesheet::sheet_tabs(over);
        let mut sheet = filesheet::sheet(general, height, &tabs, own);
        filesheet::fill_pictures(&mut sheet, |n| waits.first(&mut ctx.icons, &[n], ICON_PX));
        sheet
    }

    fn change_icon(&mut self, ctx: &mut Ctx) -> Reply {
        self.app_index.ready();
        use reprisekit::controls::filesheet::FOLDER_ICON_NAMES;
        let Some(p) = self.props.as_ref() else {
            return Reply::none();
        };
        let launcher = p.info.launcher.is_some();
        let current = match launcher {
            true => p.icon_chosen.clone().unwrap_or_else(|| p.own_icon.clone()),
            false => Some(p.shown_icon()),
        };
        let name = p
            .info
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut names: Vec<String> = if launcher {
            reprisefs::launcher::icon_names(&self.app_index, |n| ctx.icons.has_unread(n))
        } else {
            FOLDER_ICON_NAMES
                .iter()
                .filter(|n| ctx.icons.has_unread(n))
                .map(|n| n.to_string())
                .collect()
        };
        let standard = (!launcher).then(|| filesheet::STANDARD_FOLDER_ICON.to_string());
        for must in [standard, current.clone()].into_iter().flatten() {
            if !names.contains(&must) {
                names.insert(0, must);
            }
        }
        let mut waits = IconWaits::default();
        let pictures = (names.iter())
            .map(|n| waits.first(&mut ctx.icons, &[n], ICON_PX))
            .collect();
        let mut list = reprisekit::controls::iconlist::IconList::new(names, pictures, None);
        if let Some(c) = &current {
            list.pick(c);
        }
        let form = filesheet::change_icon_form(&ctx.icons.theme_name(), list, !launcher);
        self.raise(crate::dialogs::Dialog::ChangeIcon { form, name, waits })
    }

    pub(crate) fn icon_chosen(&mut self, icon: Option<String>, ctx: &mut Ctx) -> Reply {
        if let Some(p) = self.props.as_mut() {
            p.icon_chosen = Some(icon);
            wear_picks(p, ctx);
            let on = p.dirty();
            p.sheet.set_apply_enabled(on);
        }
        Reply::redraw_all()
    }

    /// The sheet wears the icons its picks waited on once they landed: true when it did.
    pub(crate) fn land_sheet_icons(&mut self, ctx: &mut Ctx) -> bool {
        let Some(p) = self.props.as_mut() else {
            return false;
        };
        let landed = p.picks.waits.landed(&mut ctx.icons);
        if landed {
            wear_picks(p, ctx);
        }
        landed
    }

    /// Whether a process started for one box (`--properties`, `--open-with`, `--print`, ...) is
    /// done: its sheet or Print is closed and no box or work is left.
    pub(crate) fn sheet_closed(&self) -> bool {
        self.props.is_none()
            && self.bin_props.is_none()
            && self.props_due.is_none()
            && self.dialogs.is_empty()
            && !self.busy()
            && self.printing.idle()
    }

    /// Whether a Properties sheet is up or on its way. It outlives the folder window
    /// ([`Explorer::close`]), so the process stays until the last one closes.
    pub(crate) fn sheets_left(&self) -> bool {
        self.props.is_some() || self.props_due.is_some() || self.bin_props.is_some()
    }

    /// The Properties sheet windows up, whose boxes stay when the folder window closes.
    pub(crate) fn kept_sheets(&self) -> Vec<WinId> {
        [
            (PROPS, self.props.is_some()),
            (crate::bin_props::BIN_PROPS, self.bin_props.is_some()),
        ]
        .into_iter()
        .filter_map(|(win, up)| up.then_some(win))
        .collect()
    }

    /// The sheet's child window, while it is up.
    pub fn props_child(&self) -> Option<Child> {
        let p = self.props.as_ref()?;
        Some(Child {
            id: PROPS,
            title: p.title(),
            size: self.forms.text.size(p.size()),
            fixed: true,
            modal: false,
        })
    }

    pub fn draw_props(&self, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        c.fill_rect(c.bounds(), forms.colors.button_face);
        if let Some(p) = &self.props {
            propsheet::draw(
                c,
                &ctx.text,
                &Paint {
                    s: 1,
                    ..forms.paint()
                },
                &p.sheet,
                true,
                forms.fonts.size_px,
            );
        }
    }

    /// Closes the sheet, the one way it goes. Its boxes, up or waiting, leave first with their
    /// cancel answer ([`Explorer::dismiss`]), so none is answered for a sheet that is gone. Its
    /// read after an Apply, still waiting on icons, goes with it.
    pub(crate) fn close_props(&mut self, ctx: &mut Ctx) -> Reply {
        let mut reply = Reply::redraw_all();
        for d in (self.dialogs).withdraw(|d| d.sheet() == Some(PROPS)) {
            reply = reply.and(self.dismiss(d, ctx));
        }
        self.props = None;
        self.props_due.take_if(|(_, _, refresh)| refresh.is_some());
        reply
    }

    /// The sheet's event loop.
    pub fn props_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if matches!(ev, Event::CloseRequest) {
            return self.close_props(ctx);
        }
        let Some(p) = self.props.as_mut() else {
            return Reply::none();
        };
        let clip = repriseapp::keys::form_clipboard(p.sheet.open().focused_edit(), &ev);
        let out = match ev {
            Event::Blink => {
                let on = !p.sheet.open().caret;
                p.sheet.open_mut().blink(on);
                return Reply::redraw();
            }
            Event::Pasted(text) => p.sheet.paste(text),
            ev => match repriseapp::keys::sheet_input(&mut p.sheet, &ev, ctx) {
                Some(ev) => ev,
                None => propsheet::Event::None,
            },
        };
        if p.follow_rights() {
            let on = p.dirty();
            p.sheet.set_apply_enabled(on);
        }
        let reply = self.props_outcome(out, ctx).with_clipboard(clip);
        reply.and(self.checksums_opened(ctx))
    }

    pub(crate) fn props_outcome(&mut self, out: propsheet::Event, ctx: &mut Ctx) -> Reply {
        match out {
            propsheet::Event::None
            | propsheet::Event::Link(_)
            | propsheet::Event::Search
            | propsheet::Event::Row => Reply::none(),
            propsheet::Event::Redraw => Reply::redraw(),
            propsheet::Event::Cancel => self.close_props(ctx),
            propsheet::Event::Ok => self.apply_props(true, ctx),
            propsheet::Event::Apply => self.apply_props(false, ctx),
            propsheet::Event::Page(_, ev) => {
                if let Some(r) = self.checksums_event(ev, ctx) {
                    return r;
                }
                if let form::Event::Pressed(CHANGE) = ev
                    && let Some((path, sheet)) =
                        (self.props.as_ref()).map(|p| (p.info.path.clone(), p.id()))
                {
                    return self.change_default(&path, sheet, ctx);
                }
                if let form::Event::Pressed(filesheet::EJECT) = ev {
                    let volume = self.sheet_volume().cloned();
                    let closed = self.close_props(ctx);
                    return match volume {
                        Some(v) => closed.and(self.eject_volume(&v, ctx)),
                        None => closed,
                    };
                }
                if let form::Event::Pressed(RESTORE) = ev
                    && let Some(item) = self.props.as_ref().and_then(|p| p.restore.clone())
                {
                    let closed = self.close_props(ctx);
                    return closed.and(self.restore_items(vec![item], ctx));
                }
                if let form::Event::Pressed(filesheet::CHANGE_ICON) = ev {
                    return self.change_icon(ctx);
                }
                if let form::Event::Pressed(filesheet::CHOOSE_PICTURE) = ev {
                    return self.choose_picture(ctx);
                }
                if let form::Event::Pressed(filesheet::RESTORE_PICTURE) = ev {
                    return self.picture_chosen(None, ctx);
                }
                if let form::Event::Pressed(filesheet::FIND_TARGET) = ev {
                    return self.find_target(ctx);
                }
                if let form::Event::Pressed(ADVANCED) = ev {
                    let subject = match self.props.as_ref() {
                        Some(Props { set: Some(s), .. }) => {
                            filesheet::Subject::Set { has_dir: s.has_dir }
                        }
                        p => filesheet::Subject::single(p.is_some_and(|p| p.info.is_dir)),
                    };
                    let robots = self.props.as_ref().and_then(|p| p.robots_shown());
                    return self.advanced_attributes(subject, robots, ctx);
                }
                if let Some(p) = self.props.as_mut() {
                    let on = p.dirty();
                    p.sheet.set_apply_enabled(on);
                }
                Reply::redraw()
            }
        }
    }

    fn find_target(&mut self, ctx: &mut Ctx) -> Reply {
        let Some((l, page, path, sheet)) = self.props.as_ref().and_then(|p| {
            let page = filesheet::shortcut_of(&p.sheet.pages)?;
            Some((p.info.launcher.clone()?, page, p.info.path.clone(), p.id()))
        }) else {
            return Reply::none();
        };
        let [target, ..] = filesheet::shortcut_values(page);
        let work = move |_: &Gate| match l.find(&target, &path) {
            Some(found) => Ok(found),
            None => Err(l.not_found_text(&target)),
        };
        let title = tr!("props-find-target-problem-with-shortcut");
        self.act(
            ctx,
            Action::reads(title.clone()).of(sheet),
            work,
            move |ex, found, ctx| match found {
                Ok(found) => Reply {
                    spawn: vec![vec![
                        "reprise-explorer".into(),
                        "--select".into(),
                        found.into_os_string(),
                    ]],
                    ..Reply::none()
                },
                Err(text) => ex.message_over(Some(sheet), &title, text, ctx),
            },
        )
    }

    fn apply_props(&mut self, close: bool, ctx: &mut Ctx) -> Reply {
        let Some(p) = self.props.as_ref() else {
            return Reply::none();
        };
        let sheet = p.id();
        if p.labelling {
            return Reply::none();
        }
        if p.restore.is_some() {
            return if close {
                self.close_props(ctx)
            } else {
                Reply::none()
            };
        }
        if let (Some(picked), Some(label)) = (p.relabel.clone(), p.label_move()) {
            return self.relabel_from_sheet(picked, label, sheet, close, ctx);
        }
        if let Some(set) = &p.set {
            let (paths, attrs, hidden) = (set.paths.clone(), p.attrs(), p.hidden());
            let Some(icon) = p.icon_chosen.clone() else {
                return self.apply_set_props(paths, attrs, hidden, close, sheet, ctx);
            };
            let dirs = paths.clone();
            let work = move |gate: &Gate| {
                if !dirs.first().is_some_and(|d| gate.change(d)) {
                    return;
                }
                for dir in dirs.iter().filter(|d| reprisefs::props::is_real_dir(d)) {
                    if let Err(e) = reprisefs::meta::set_folder_icon(dir, icon.as_deref()) {
                        log::warn!(
                            "properties: could not set the icon of {}: {e}",
                            dir.display()
                        );
                    }
                }
            };
            return self.act(
                ctx,
                Action::changes(tr!("props-apply-props-properties")).of(sheet),
                work,
                move |ex, (), ctx| {
                    if attrs.is_empty() && hidden.is_none() {
                        return ex.finish_set_props(paths.clone(), &paths, close, sheet, ctx);
                    }
                    ex.apply_set_props(paths, attrs, hidden, close, sheet, ctx)
                },
            );
        }
        let new_name = match p.name_to_write(&self.globs) {
            Ok(name) => name,
            Err(text) => {
                return self.message_over(Some(sheet), &tr!("props-apply-props-rename"), text, ctx);
            }
        };
        let (attrs, hidden) = (p.attrs(), p.hidden());
        let summary = p.summary_moves();
        let folder_icon = p.folder_icon_move();
        let picture = p.picture_move();
        let launcher = p.launcher_edits();
        let own_icon =
            (p.icon_chosen.as_ref()).and_then(|icon| p.picks.picture.own_icon(icon.as_deref()));
        if new_name.is_none()
            && attrs.is_empty()
            && hidden.is_none()
            && summary.is_empty()
            && folder_icon.is_none()
            && picture.is_none()
            && launcher.is_empty()
        {
            if close {
                return self.close_props(ctx);
            }
            return Reply::none();
        }
        let info = p.info.clone();
        let (path, name) = (p.info.path.clone(), p.info.name.clone());
        let look_inside = (attrs.boxes() || hidden.is_some()) && p.info.is_dir;
        let (at, moves) = (path.clone(), attrs.clone());
        let work = move |gate: &Gate| -> Result<bool, String> {
            // The write that follows says what another item under this name means.
            if !gate.change(&at) || moves.check(&at).is_err() {
                return Ok(false);
            }
            // The description goes first, while the file is where the sheet found it; the rest
            // may rename it.
            if let Err(e) = reprisefs::meta::write_summary(&at, &summary) {
                return Err(tr!(
                    "props-apply-props-cannot-change-name-e",
                    name = name,
                    e = reprisekit::ioerr::why(&e)
                ));
            }
            if !launcher.is_empty()
                && let Err(e) =
                    reprisefs::shortcuticon::write_keys(&at, &launcher, own_icon.as_ref())
            {
                return Err(tr!(
                    "props-apply-props-cannot-change-name-e",
                    name = name,
                    e = reprisekit::ioerr::why(&e)
                ));
            }
            let look = reprisefs::meta::FolderLook {
                icon: folder_icon.as_ref().map(|i| i.as_deref()),
                picture: picture.as_ref().map(|p| p.as_deref()),
            };
            if let Err(e) = reprisefs::meta::set_folder_look(&at, look) {
                return Err(look_failed_text(&name, picture.is_some(), &e));
            }
            Ok(look_inside && folder_has_contents(&at))
        };
        self.act(
            ctx,
            Action::changes(tr!("props-apply-props-properties")).of(sheet),
            work,
            move |ex, pre, ctx| {
                let ask = match pre {
                    Ok(ask) => ask,
                    Err(text) => {
                        return ex.message_over(
                            Some(sheet),
                            &tr!("props-apply-props-properties"),
                            text,
                            ctx,
                        );
                    }
                };
                if new_name.is_none() && attrs.is_empty() && hidden.is_none() {
                    return ex.finish_props(&path, &path, close, sheet, ctx);
                }
                if !ask {
                    return ex.write_props(info, sheet, new_name, attrs, hidden, false, close, ctx);
                }
                // The question goes with its sheet ([`Explorer::close_props`]).
                if !ex.sheet_up(sheet) {
                    return ex.finish_props(&path, &path, close, sheet, ctx);
                }
                let form = attr_form(
                    &attrs,
                    hidden,
                    filesheet::Subject::Folder,
                    &ex.dialog_text,
                    ex.forms.fonts.size_px,
                    ex.forms.text,
                );
                ex.raise(crate::dialogs::Dialog::AttrConfirm(AttrConfirm {
                    set: None,
                    new_name,
                    attrs,
                    hidden,
                    close,
                    form,
                }))
            },
        )
    }

    fn apply_set_props(
        &mut self,
        paths: Vec<PathBuf>,
        attrs: AttrMoves,
        hidden: Option<bool>,
        close: bool,
        sheet: SheetId,
        ctx: &mut Ctx,
    ) -> Reply {
        if attrs.is_empty() && hidden.is_none() {
            if close {
                return self.close_props(ctx);
            }
            return Reply::none();
        }
        let looked = paths.clone();
        let asks = attrs.boxes() || hidden.is_some();
        let work = move |_: &Gate| {
            asks && looked
                .iter()
                .any(|p| reprisefs::props::is_real_dir(p) && folder_has_contents(p))
        };
        self.act(
            ctx,
            Action::reads(tr!("props-apply-set-props-properties")).of(sheet),
            work,
            move |ex, ask, ctx| {
                if !ask {
                    return ex.write_set_props(paths, attrs, hidden, false, close, sheet, ctx);
                }
                // The question goes with its sheet ([`Explorer::close_props`]).
                if !ex.sheet_up(sheet) {
                    return ex.finish_set_props(paths.clone(), &paths, close, sheet, ctx);
                }
                let form = attr_form(
                    &attrs,
                    hidden,
                    filesheet::Subject::Set { has_dir: true },
                    &ex.dialog_text,
                    ex.forms.fonts.size_px,
                    ex.forms.text,
                );
                ex.raise(crate::dialogs::Dialog::AttrConfirm(AttrConfirm {
                    set: Some(paths),
                    new_name: None,
                    attrs,
                    hidden,
                    close,
                    form,
                }))
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn write_set_props(
        &mut self,
        paths: Vec<PathBuf>,
        attrs: AttrMoves,
        hidden: Option<bool>,
        tree: bool,
        close: bool,
        sheet: SheetId,
        ctx: &mut Ctx,
    ) -> Reply {
        let was = paths.clone();
        let picked = attrs.allow.clone();
        let work = move |gate: &Gate| {
            if !paths.first().is_some_and(|p| gate.change(p)) {
                return (None, Vec::new());
            }
            let mut w = reprisefs::props::write_set(paths, attrs, hidden, tree);
            let mut undos: Vec<_> = (w.renames.iter().cloned())
                .map(|(from, to, id)| vec![Undoable::Rename { from, to, id }])
                .collect();
            undos.extend(Some(std::mem::take(&mut w.allowed)).filter(|a| !a.is_empty()));
            (Some(w), undos)
        };
        self.act_undoably(
            ctx,
            Action::changes(tr!("props-write-set-props-properties")).of(sheet),
            work,
            move |ex, w, ctx| {
                let Some(w) = w else {
                    return Reply::none();
                };
                let moved = (w.renames.iter())
                    .filter_map(|(from, to, _)| ex.follow_rename(from, to, ctx))
                    .fold(Reply::none(), Reply::and);
                ex.allow_inside(w.whole, picked, ctx);
                let failed = w.failed.first().map(|(p, e)| change_failed_text(p, e));
                let kept = reprisefs::rights::kept_box(&w.kept);
                let tell = move |ex: &mut Explorer, ctx: &mut Ctx| {
                    let title = tr!("props-write-set-props-properties");
                    let failed = failed.map(|text| ex.message_over(Some(sheet), &title, text, ctx));
                    let kept =
                        kept.map(|(title, text)| ex.warning_over(Some(sheet), &title, text, ctx));
                    failed.unwrap_or_default().and(kept.unwrap_or_default())
                };
                // Raised before Apply reads the sheet again, which keeps its boxes; after OK
                // closed it, a box covers the folder window.
                let reply = match close {
                    true => {
                        let reply = ex.finish_set_props(w.now, &was, close, sheet, ctx);
                        reply.and(tell(ex, ctx))
                    }
                    false => {
                        let shown = tell(ex, ctx);
                        (ex.finish_set_props(w.now, &was, close, sheet, ctx)).and(shown)
                    }
                };
                reply.and(moved)
            },
        )
    }

    /// The folder is read again after a set's write for `was`, now at `now`; sheet `sheet`,
    /// while it is up, closes on OK, and the sheet showing `was` is read again
    /// ([`Explorer::sheet_showing`]).
    fn finish_set_props(
        &mut self,
        now: Vec<PathBuf>,
        was: &[PathBuf],
        close: bool,
        sheet: SheetId,
        ctx: &mut Ctx,
    ) -> Reply {
        let reply = self.refresh(ctx);
        let Some(target) = self.sheet_showing(sheet, was) else {
            return Reply {
                redraw_all: true,
                ..reply
            };
        };
        let caption = self.props.as_ref().map(|p| p.caption.clone());
        let shown = match caption {
            Some(caption) if !(close && target == sheet) => {
                let chosen: Vec<(PathBuf, String)> = (now.iter())
                    .filter_map(|p| {
                        Some((p.clone(), p.file_name()?.to_string_lossy().into_owned()))
                    })
                    .collect();
                let (apps, globs) = (self.app_index.clone(), self.globs.clone());
                let defaults = self.sheet_defaults(ctx);
                let work =
                    move |_: &Gate| glance_set_items(&chosen, &apps, &globs, defaults.as_deref());
                let was = was.to_vec();
                self.act(
                    ctx,
                    Action::reads(tr!("props-finish-set-props-properties")).of(target),
                    work,
                    move |ex, items, ctx| {
                        ex.refresh_sheet(target, &was, SheetRead::Set(items, caption), ctx)
                    },
                )
            }
            _ => self.close_props(ctx),
        };
        Reply {
            redraw_all: true,
            ..reply.and(shown)
        }
    }

    /// Writes the name and attributes sheet `sheet` asked for to `info`'s file.
    #[allow(clippy::too_many_arguments)]
    fn write_props(
        &mut self,
        info: FileInfo,
        sheet: SheetId,
        new_name: Option<std::ffi::OsString>,
        attrs: AttrMoves,
        hidden: Option<bool>,
        tree: bool,
        close: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let old = info.file_name();
        let selected = self.selection_paths() == [info.path.clone()];
        let to = new_name.map(|name| info.path.with_file_name(name));
        let from = info.path.clone();
        let picked = attrs.allow.clone();
        let work = move |gate: &Gate| -> (Option<Result<_, String>>, crate::acting::Entries) {
            if !gate.change(&from) {
                return (None, Vec::new());
            }
            if let Err(e) = attrs.check(&from) {
                return (Some(Ok((None, from, Err(e), false))), Vec::new());
            }
            // Carries the item's `.hidden` line over to the new name.
            if let Some(to) = &to
                && let Err(e) = reprisefs::hidden::rename(&from, to)
            {
                return (
                    Some(Err(reprisefs::names::failed_text(&old, &e))),
                    Vec::new(),
                );
            }
            let renamed = to.clone().map(|to| {
                let id = reprisefs::undo::file_id(&to);
                let from = from.clone();
                Undoable::Rename { from, to, id }
            });
            let path = to.clone().unwrap_or(from);
            let before = attrs.before(&path);
            let write = reprisefs::props::write_item(&path, &attrs, hidden, tree);
            let undo = before.and_then(|b| b.undo(&path));
            let whole = attrs.whole(&path);
            let undos = [renamed, undo].into_iter().flatten().map(|u| vec![u]);
            (Some(Ok((to, path, write, whole))), undos.collect())
        };
        self.act_undoably(
            ctx,
            Action::changes(tr!("props-write-props-properties")).of(sheet),
            work,
            move |ex, done, ctx| {
                let (renamed, path, write, whole) = match done {
                    None => return Reply::none(),
                    Some(Err(text)) => {
                        return ex.message_over(
                            Some(sheet),
                            &tr!("props-write-props-rename"),
                            text,
                            ctx,
                        );
                    }
                    Some(Ok(done)) => done,
                };
                let moved = (renamed.as_ref()).and_then(|to| ex.follow_rename(&info.path, to, ctx));
                if whole && write.is_ok() {
                    ex.allow_inside(vec![path.clone()], picked, ctx);
                }
                let written = ex.attrs_written(write, &path, &info.path, close, sheet, ctx);
                if let Some(to) = renamed.filter(|_| selected) {
                    ex.select_renamed(to, ctx);
                }
                moved.unwrap_or_default().and(written)
            },
        )
    }

    /// Changes who can open the folders `whole` and everything in them, on a job.
    fn allow_inside(
        &mut self,
        whole: Vec<PathBuf>,
        picked: Option<reprisefs::rights::Picked>,
        ctx: &mut Ctx,
    ) {
        let Some(picked) = picked else { return };
        let from = self.place.title_in(&self.shares.shares);
        let room = Some(reprisefs::rights::Room::default());
        let job = crate::removing::PendingRemoval::allow(whole, picked, room, from);
        self.remove(job, ctx);
    }

    /// The job of [`Explorer::allow_inside`] for `paths` ended: a sheet showing them, with nothing
    /// typed or picked since, is read again.
    pub(crate) fn rights_written(&mut self, paths: &[PathBuf], ctx: &mut Ctx) -> Reply {
        let Some(p) = self.props.as_ref().filter(|p| !p.dirty()) else {
            return Reply::none();
        };
        let (sheet, one) = (p.id(), p.info.path.clone());
        match p.set.as_ref().map(|s| s.paths.clone()) {
            Some(all) if all.iter().any(|a| paths.contains(a)) => {
                self.finish_set_props(all.clone(), &all, false, sheet, ctx)
            }
            None if paths.contains(&one) => self.finish_props(&one, &one, false, sheet, ctx),
            _ => Reply::none(),
        }
    }

    pub(crate) fn attrs_confirmed(&mut self, a: AttrConfirm, ctx: &mut Ctx) -> Reply {
        let tree = attr_tree_picked(&a.form);
        let Some((info, sheet)) = self.props.as_ref().map(|p| (p.info.clone(), p.id())) else {
            return Reply::redraw_all();
        };
        if let Some(paths) = a.set {
            return self.write_set_props(paths, a.attrs, a.hidden, tree, a.close, sheet, ctx);
        }
        let (new_name, attrs, hidden) = (a.new_name, a.attrs, a.hidden);
        self.write_props(info, sheet, new_name, attrs, hidden, tree, a.close, ctx)
    }

    /// The attribute write to `path`, the file sheet `sheet` showed at `was`, landed.
    pub(crate) fn attrs_written(
        &mut self,
        write: std::io::Result<()>,
        path: &Path,
        was: &Path,
        close: bool,
        sheet: SheetId,
        ctx: &mut Ctx,
    ) -> Reply {
        let Err(e) = write else {
            return self.finish_props(path, was, close, sheet, ctx);
        };
        // Raised before the sheet is read again, which keeps its boxes.
        let text = change_failed_text(path, &reprisekit::ioerr::why(&e));
        let shown = self.message_over(
            Some(sheet),
            &tr!("props-attrs-written-properties"),
            text,
            ctx,
        );
        shown.and(self.finish_props(path, was, false, sheet, ctx))
    }

    pub(crate) fn attrs_cancelled(&mut self) -> Reply {
        if let Some(p) = self.props.as_mut() {
            let was = p.opened_read_only;
            p.general_mut().set_check_state(READ_ONLY, was);
            let hidden = match &p.set {
                Some(set) => filesheet::shared_state(set.hidden),
                None => filesheet::shared_state(Some(p.info.hidden)),
            };
            p.general_mut().set_check_state(filesheet::HIDDEN, hidden);
            p.adv = None;
            p.follow_rights();
            let on = p.dirty();
            p.sheet.set_apply_enabled(on);
        }
        Reply::redraw_all()
    }

    pub(crate) fn advanced_chosen(&mut self, form: &form::Form) -> Reply {
        if let Some(p) = self.props.as_mut() {
            p.adv = Some(filesheet::robots_chosen(form));
            let on = p.dirty();
            p.sheet.set_apply_enabled(on);
        }
        Reply::redraw_all()
    }

    /// The folder is read again after a write to `path`, the file sheet `sheet` showed at `was`;
    /// sheet `sheet`, while it is up, closes on OK, and the sheet showing `was` is read again
    /// ([`Explorer::sheet_showing`]).
    fn finish_props(
        &mut self,
        path: &Path,
        was: &Path,
        close: bool,
        sheet: SheetId,
        ctx: &mut Ctx,
    ) -> Reply {
        let reply = self.refresh(ctx);
        let target = self.sheet_showing(sheet, &[was.to_path_buf()]);
        let Some((p, target)) = self.props.as_ref().zip(target) else {
            return Reply {
                redraw_all: true,
                ..reply
            };
        };
        if close && target == sheet {
            return self.close_props(ctx);
        }
        let listed = self.index_of(path).and_then(|j| self.items.get(j));
        // Another sheet's Name field holds the name it opened with, not the one written.
        let name = match (listed, p.name()) {
            (Some(it), _) => Some(it.label().to_string()),
            _ if target != sheet => None,
            (None, typed) if typed.is_empty() => Some(p.info.name.clone()),
            (None, _) => path.file_name().map(|name| {
                let name = name.to_string_lossy();
                let shown = name.strip_suffix(p.info.hidden_ext.as_str());
                shown.unwrap_or(&name).to_string()
            }),
        };
        let caption = (p.caption != p.info.name).then(|| p.caption.clone());
        let (path, apps, globs) = (
            path.to_path_buf(),
            self.app_index.clone(),
            self.globs.clone(),
        );
        let defaults = self.sheet_defaults(ctx);
        let (scale, u) = (ctx.icons.scale(), ctx.forms().text);
        let work = move |_: &Gate| {
            let name = name.unwrap_or_else(|| reprisefs::listing::label_at(&path));
            (
                glance(&path, &name, &apps, &globs, defaults.as_deref(), scale, u),
                name,
            )
        };
        let was = vec![was.to_path_buf()];
        let sheet = self.act(
            ctx,
            Action::reads(tr!("props-finish-props-properties")),
            work,
            move |ex, (glanced, name), ctx| match glanced {
                Ok(g) => {
                    let caption = caption.unwrap_or(name);
                    ex.refresh_sheet(target, &was, SheetRead::One(g, caption), ctx)
                }
                _ => Reply::redraw_all(),
            },
        );
        Reply {
            redraw_all: true,
            ..reply.and(sheet)
        }
    }

    /// The sheet's Change...: the Open With chooser with "always" checked and greyed, since this
    /// one only writes the default.
    fn change_default(&mut self, path: &Path, sheet: SheetId, ctx: &mut Ctx) -> Reply {
        self.choose_program_for(path, Some(sheet), ctx)
    }

    /// Sheet `sheet`'s opens-with line names the program its Change... picked, and wears its
    /// icon.
    pub(crate) fn props_set_opens_with(
        &mut self,
        sheet: SheetId,
        name: String,
        icon: Option<String>,
        ctx: &mut Ctx,
    ) {
        let Some(p) = self.props.as_mut().filter(|p| p.id() == sheet) else {
            return;
        };
        p.general_mut().set_text("v_opens", &name);
        p.picks.opens_icon = Some(icon);
        wear_picks(p, ctx);
    }
}

/// What Change Icon's and Change...'s picks wear stand-ins for, till their icons land.
#[derive(Default)]
pub(crate) struct Picks {
    /// The icon of the program Change... picked.
    opens_icon: Option<Option<String>>,
    waits: IconWaits,
    pub(crate) picture: crate::props_picture::PicturePick,
}

/// The sheet wears the icons of its picks: Change Icon's on the Shortcut page or Customize's
/// picture and preview (Choose Picture...'s picture over the preview), and Change...'s program
/// beside its name. Stand-ins while they decode.
pub(crate) fn wear_picks(p: &mut Props, ctx: &mut Ctx) {
    let u = ctx.forms().text;
    let shown = p.shown_icon();
    let waits = &mut p.picks.waits;
    *waits = IconWaits::default();
    let shortcut =
        (p.sheet.pages.iter()).position(|q| q.item(filesheet::SHORTCUT_IDS[0]).is_some());
    if p.info.launcher.is_some()
        && let Some(Some(name)) = &p.icon_chosen
        && let Some(k) = shortcut
    {
        match waits.get(&mut ctx.icons, name, u.icon(ICON_PX)) {
            Ok(Some(c)) | Err(c) => {
                p.sheet.pages[k].set_picture("icon", iconview::with_shortcut_arrow(c));
            }
            Ok(None) => {}
        }
    }
    let customize = (p.sheet.pages.iter()).any(|q| q.item(filesheet::CUSTOM_ICON).is_some());
    if (p.icon_chosen.is_some() || p.picture_chosen.is_some()) && customize {
        wear_folder_icon(&mut p.sheet, &shown, waits, ctx);
    }
    if let Some(icon) = &p.picks.opens_icon {
        let px = u.icon(filesheet::APP_ICON_PX);
        let canvas = (icon.as_deref()).and_then(|n| waits.first(&mut ctx.icons, &[n], px));
        if let Some(it) = p.general_mut().item_mut("opens_icon")
            && let Control::Picture { canvas: c, .. } = &mut it.control
        {
            *c = canvas;
        }
    }
    if customize {
        crate::props_picture::wear_picture(p);
    }
}

/// The most characters (grapheme clusters) of the first name a several-item sheet's caption
/// keeps.
const SET_CAPTION_CHARS: usize = 24;

/// A several-item sheet's caption: the first item's name, cut to [`SET_CAPTION_CHARS`], and
/// a mark for the rest.
pub(crate) fn set_caption(first: &str) -> String {
    use reprisekit::text::first_graphemes;
    let first = match first_graphemes(first, SET_CAPTION_CHARS).len() == first.len() {
        true => first.to_string(),
        false => format!(
            "{}...",
            first_graphemes(first, SET_CAPTION_CHARS - 3).trim_end()
        ),
    };
    tr!("props-set-caption", first = first)
}

fn shortcut_facts(info: &FileInfo, l: &reprisefs::launcher::Launcher) -> filesheet::ShortcutFacts {
    filesheet::ShortcutFacts {
        name: info.name.clone(),
        target_type: l.target_type.clone(),
        target_location: (l.location.as_deref()).map_or_else(String::new, crate::place::shown),
        symlink: l.kind == reprisefs::launcher::Kind::Symlink,
        fields: l.fields(),
    }
}

/// Why OK or Apply could not write the folder's icon or, with `picture`, its picture.
fn look_failed_text(name: &str, picture: bool, e: &std::io::Error) -> String {
    use std::io::ErrorKind::{PermissionDenied, ReadOnlyFilesystem};
    let link = (e.get_ref()).is_some_and(|i| i.is::<reprisefs::meta::DirectoryIsLink>());
    if link {
        return tr!("props-apply-props-directory-is-a-link", name = name);
    }
    match (picture, e.kind()) {
        (true, PermissionDenied | ReadOnlyFilesystem) => tr!(
            "props-apply-props-no-permission-for-the-picture-of-name",
            name = name
        ),
        (true, _) => tr!(
            "props-apply-props-cannot-change-the-picture-of-name",
            name = name,
            e = reprisekit::ioerr::why(e)
        ),
        (false, _) => tr!(
            "props-apply-props-cannot-change-the-icon-of-name",
            name = name,
            e = reprisekit::ioerr::why(e)
        ),
    }
}

/// The box for an attribute of `path` that could not be written, `why` in words.
fn change_failed_text(path: &Path, why: &str) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    tr!(
        "props-change-failed",
        name = name.to_string_lossy().into_owned(),
        e = why
    )
}

/// The path, the sheet field's name and the caption's name for `place`'s own sheet, or `None`
/// where there is no sheet. Shell folders are titled by their shell names while the field keeps
/// the real directory name, so OK cannot rename `$HOME` to "<user>'s Home".
fn place_sheet_of(
    place: &crate::place::Place,
    shares: &[reprisefs::netshare::Share],
) -> Option<(PathBuf, String, String)> {
    use crate::place::Place;
    match place {
        Place::Computer | Place::RecycleBin => None,
        place => {
            let dir = place.path()?;
            // A folder reached through a symlink gets its own sheet, not the link's.
            let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
            let name = match place {
                Place::Folder(_) => place.title_in(shares),
                _ => dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| place.title()),
            };
            Some((dir, name, place.title_in(shares)))
        }
    }
}

/// A file's sheet facts and what its sheet icon is drawn from, read on a listing thread with the
/// icon files the sheet wears, decoded at `scale`.
pub(crate) struct Glanced {
    info: FileInfo,
    /// The drive mounted at the path, whose sheet is the drive's ([`drive_at`]).
    drive: Option<reprisefs::places::Drive>,
    icon: SheetIcon,
    files: Vec<(String, i32, Option<Canvas>)>,
    scale: i32,
    /// The sheet opens on its Customize page.
    customize: bool,
}

/// What a sheet is built from once read, kept till the theme icons it wears are ready.
pub(crate) enum SheetRead {
    /// A file's or folder's sheet, and its caption.
    One(Glanced, String),
    /// A Recycle Bin item's.
    Bin(Glanced, reprisefs::listing::Item),
    /// The combined sheet over several items, and its caption.
    Set(Vec<FileInfo>, String),
    /// Computer's unmounted volume's.
    Volume(reprisefs::udisks::Volume),
}

enum SheetIcon {
    /// A folder, with its own `.directory` icon.
    Folder(Option<String>),
    /// A shortcut's icon.
    Shortcut(String),
    /// A file of this type.
    File(Option<String>),
    /// A program file (an executable script or binary) of this type.
    Program(Option<String>),
}

fn glance(
    path: &Path,
    name: &str,
    apps: &[reprisefs::apps::AppEntry],
    globs: &reprisefs::apps::MimeDb,
    defaults: Option<&Defaults>,
    scale: i32,
    u: TextUnits,
) -> std::io::Result<Glanced> {
    let mut info = reprisefs::props::glance_in(path, name, apps, globs, defaults)?;
    let meta = std::fs::metadata(&info.path).ok();
    let icon = if info.path.is_dir() {
        SheetIcon::Folder(reprisefs::meta::folder_icon(&info.path))
    } else if let Some(sc) =
        (meta.as_ref()).and_then(|m| reprisefs::apps::shortcut_at(&info.path, m))
    {
        SheetIcon::Shortcut(sc.icon().to_string())
    } else if let Some(e) = menu_entry(&info.path, apps) {
        SheetIcon::Shortcut(e.icon.clone().unwrap_or_else(|| PROGRAM_ICON.into()))
    } else {
        let mime = reprisefs::apps::mime_of_in(globs, &info.path);
        match meta.and_then(|m| reprisefs::program::program(&info.path, &m)) {
            Some(_) => SheetIcon::Program(mime),
            None => SheetIcon::File(mime),
        }
    };
    let own = match &icon {
        SheetIcon::Folder(own) => own.as_deref(),
        SheetIcon::Shortcut(name) => Some(name.as_str()),
        SheetIcon::File(_) | SheetIcon::Program(_) => None,
    };
    let mut wanted = vec![
        (own, u.icon(ICON_PX)),
        (
            info.opens_with_icon.as_deref(),
            u.icon(filesheet::APP_ICON_PX),
        ),
    ];
    if info.is_dir {
        let own = info.own_icon.as_deref();
        wanted.extend([(own, ICON_PX), (own, filesheet::PREVIEW_PX)]);
    }
    let mut files: Vec<(String, i32, Option<Canvas>)> = Vec::new();
    for (file, px) in wanted {
        if let Some(f) = file.filter(|f| f.starts_with('/'))
            && !files.iter().any(|(g, p, _)| g == f && *p == px)
        {
            let art = reprisekit::icontheme::decode_file(Path::new(f), px, scale);
            files.push((f.to_string(), px, art));
        }
    }
    if let SheetIcon::File(Some(mime)) = &icon
        && mime.starts_with("image/")
        && let Probe::Read(m) = crate::mediaprobe::read_picture(&info.path)
    {
        (info.taken, info.camera) = (m.taken, m.camera);
    }
    let drive = info.is_dir.then(|| drive_at(&info.path)).flatten();
    Ok(Glanced {
        info,
        drive,
        icon,
        files,
        scale,
        customize: false,
    })
}

/// The drive mounted at `path` ([`reprisefs::places::drive_at`]), read only when `path` is a
/// mount point.
fn drive_at(path: &Path) -> Option<reprisefs::places::Drive> {
    use std::os::unix::fs::MetadataExt;
    let dev = |p: &Path| std::fs::metadata(p).map(|m| m.dev()).ok();
    let top = path.parent().is_none_or(|up| dev(up) != dev(path));
    top.then(|| reprisefs::places::drive_at(path)).flatten()
}

const PROGRAM_ICON: &str = "application-x-executable";

/// The Start menu's entry read from the file at `path`, as the menu names and draws it.
fn menu_entry<'a>(
    path: &Path,
    apps: &'a [reprisefs::apps::AppEntry],
) -> Option<&'a reprisefs::apps::AppEntry> {
    menu_entry_in(path, apps, &reprisefs::apps::default_dirs())
}

/// [`menu_entry`] with the applications folders `dirs`.
pub(crate) fn menu_entry_in<'a>(
    path: &Path,
    apps: &'a [reprisefs::apps::AppEntry],
    dirs: &[PathBuf],
) -> Option<&'a reprisefs::apps::AppEntry> {
    let file = reprisefs::apps::DesktopId::from_file_name(path.file_name()?.to_str()?)?;
    (apps.iter())
        .filter(|e| e.id.as_str().ends_with(file.as_str()))
        .find(|e| reprisefs::apps::find_file_in(dirs, &e.id).as_deref() == Some(path))
}

/// Puts the description a read landed (None: the generic type) into the sheet's blank Type line
/// or, for a symlink or a document's shortcut, its Target type.
pub(crate) fn fill_type(p: &mut Props, described: Option<String>) -> bool {
    use reprisefs::launcher::Kind;
    use reprisekit::text::escape_mnemonic;
    let generic = reprisefs::props::generic_type_name;
    p.info.describing = None;
    let target = (p.info.launcher.as_mut()).filter(|l| l.kind != Kind::Web);
    if let Some(l) = target {
        let to = l.opens().unwrap_or_else(|| PathBuf::from(&l.target));
        l.target_type = described.unwrap_or_else(|| generic(&to));
        let shown = escape_mnemonic(&l.target_type);
        for page in &mut p.sheet.pages {
            page.set_text("sc_type", &shown);
        }
        return true;
    }
    let text = match (described, &p.restore) {
        (Some(d), _) => d,
        // A Recycle Bin item keeps the generic type of its original name.
        (None, Some(_)) => return false,
        (None, None) => generic(&p.info.path),
    };
    // The Recycle Bin item's page shows its Type as plain lines, the General page as a label.
    let shown = match p.restore {
        Some(_) => text.clone(),
        None => escape_mnemonic(&text),
    };
    p.general_mut().set_text("v_type", &shown);
    p.info.type_name = text;
    true
}

/// Each of `chosen` (path and label) that answers, for the combined sheet.
fn glance_set_items(
    chosen: &[(PathBuf, String)],
    apps: &[reprisefs::apps::AppEntry],
    globs: &reprisefs::apps::MimeDb,
    defaults: Option<&Defaults>,
) -> Vec<FileInfo> {
    // A set's Type line does not fill in later, so a type only home's database describes
    // reads as the generic one.
    let glance = |(path, label): &(PathBuf, String)| {
        let mut info = reprisefs::props::glance_among(path, label, apps, globs, defaults)
            .inspect_err(|e| log::warn!("properties: {}: {e}", path.display()))
            .ok()?;
        if info.type_name.is_empty() {
            info.type_name = reprisefs::props::generic_type_name(path);
        }
        Some(info)
    };
    chosen.iter().filter_map(glance).collect()
}

/// The sheet's picture of `icon`: the first name the theme has that decodes, a blank
/// stand-in noted in `waits` while one decodes off the loop.
fn props_icon(icon: &SheetIcon, px: i32, waits: &mut IconWaits, ctx: &mut Ctx) -> Option<Canvas> {
    crate::icons::picked_icon(waits, &mut ctx.icons, px, |has| match icon {
        SheetIcon::Folder(own) => crate::icons::sheet_folder_icon(
            own.as_deref().unwrap_or(filesheet::STANDARD_FOLDER_ICON),
            has,
        ),
        SheetIcon::Shortcut(name) => name.clone(),
        SheetIcon::File(mime) => reprisefs::icons::pick_icon(mime.as_deref(), has),
        SheetIcon::Program(mime) => reprisefs::icons::pick_program_icon(mime.as_deref(), has),
    })
}

/// Customize's picture and preview wear `icon`, fetched by `get` at each size.
fn show_folder_icon(
    sheet: &mut PropSheet,
    icon: &str,
    mut get: impl FnMut(&str, i32) -> Option<Canvas>,
) {
    for (id, px) in [
        (filesheet::CUSTOM_ICON, ICON_PX),
        (filesheet::CUSTOM_PREVIEW, filesheet::PREVIEW_PX),
    ] {
        let canvas = get(icon, px);
        for page in &mut sheet.pages {
            if let Some(it) = page.item_mut(id)
                && let Control::Picture { canvas: c, .. } = &mut it.control
            {
                *c = canvas.clone();
            }
        }
    }
}

/// [`show_folder_icon`] with `icon`, or the standard folder where the theme lacks it or it lands
/// broken; stand-ins noted in `waits` while it decodes.
fn wear_folder_icon(sheet: &mut PropSheet, icon: &str, waits: &mut IconWaits, ctx: &mut Ctx) {
    let mut icon = crate::icons::sheet_folder_icon(icon, &|n| ctx.icons.has_unread(n));
    if waits.get(&mut ctx.icons, &icon, ICON_PX) == Ok(None) {
        ctx.icons.refuse(&icon);
        icon = filesheet::STANDARD_FOLDER_ICON.to_string();
    }
    show_folder_icon(sheet, &icon, |n, px| waits.first(&mut ctx.icons, &[n], px));
}

/// Change Icon's list wears the icons its stand-ins waited on once they landed, and a name that
/// landed broken leaves the list: true when it changed.
pub(crate) fn land_change_icons(
    form: &mut form::Form,
    waits: &mut IconWaits,
    icons: &mut IconCache,
) -> bool {
    if !waits.landed(icons) {
        return false;
    }
    *waits = IconWaits::default();
    let Some(list) = filesheet::change_icon_list_mut(form) else {
        return false;
    };
    let mut gone = Vec::new();
    for (name, icon) in list.names.iter().zip(&mut list.icons) {
        match waits.get(icons, name, ICON_PX) {
            Ok(None) if icon.is_some() => gone.push(name.clone()),
            Ok(art) => *icon = art,
            Err(blank) => *icon = Some(blank),
        }
    }
    filesheet::change_icon_drop(form, &gone);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_executable_script_wears_the_program_icon_and_a_plain_one_its_types() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("a temp dir");
        let globs = reprisefs::apps::MimeDb::empty();
        let icon = |name: &str, mode: u32| {
            let path = dir.path().join(name);
            std::fs::write(&path, "#!/bin/sh\necho hi\n").expect("write");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("chmod");
            glance(&path, name, &[], &globs, None, 1, TextUnits::ONE)
                .expect("glance")
                .icon
        };
        assert!(matches!(icon("run.sh", 0o755), SheetIcon::Program(_)));
        assert!(matches!(icon("notes.sh", 0o644), SheetIcon::File(_)));
    }
}
