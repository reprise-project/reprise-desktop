//! reprise-diskusage FOLDER: a folder's entries largest first with a bar each, sizes filling in as
//! [`reprisefs::usage::Scan`] counts. docs/programs.md covers what the window does.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("diskusage");

mod cleanup;
mod model;

use cleanup::{Cleanup, First, Msg};
use model::{Line, SHARE};
use repriseapp::asks::{Answer, Asks};
use repriseapp::cmdbar::{self, Bar};
use repriseapp::ctxmenu::{Popup, Step, item};
use repriseapp::detailslist::{List, Press};
use repriseapp::filedlg::{Driven, Host};
use repriseapp::oneshot::{MsgBox, NoticeBox};
use repriseapp::{
    App, BTN_LEFT, BTN_RIGHT, Ctx, Event, KeyInput, MAIN, PointerInput, Poster, Reply, WinId,
};
use reprisefs::apps::MimeDb;
use reprisefs::bincap::{self, BinLack, ConfirmKind};
use reprisefs::cleanup::{Found, Part, Places};
use reprisefs::owners::Others;
use reprisefs::props::short_size;
use reprisefs::usage::{Kind, ROOT, Scan, Sort};
use reprisekit::access::{ROOT as ACCESS_ROOT, Tree};
use reprisekit::classic::widgets::BUTTON_H;
use reprisekit::controls::dlgtemplate::{self, FOLDER_TEXT_H, Template};
use reprisekit::controls::editmenu;
use reprisekit::controls::filedlg::{self, DlgMode, FileDlg};
use reprisekit::controls::form::{self, Form, Item};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::listview::{self, Column, Rows};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::msgbox::{Fields, Message};
use reprisekit::icontheme::IconCache;
use reprisekit::look::Paint;
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::keysym;
use reprisekit::theme::TextUnits;
use reprisekit::tr;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

const CLIENT: (i32, i32) = (620, 460);
const MARGIN: i32 = 8;
const PATH_Y: i32 = 40;
const STATUS_Y: i32 = 58;
const DISK_Y: i32 = 76;
/// The lines of text over the list.
const LINES: [(&str, i32); 3] = [("path", PATH_Y), ("status", STATUS_Y), ("disk", DISK_Y)];
/// Where the list starts and how much room it leaves under it, at 100% text.
const LIST_Y: i32 = 96;
fn columns() -> [(String, i32, bool); 4] {
    [
        (tr!("column-name"), 240, false),
        (tr!("column-size"), 80, true),
        (tr!("column-share"), 150, false),
        (tr!("column-files"), 80, true),
    ]
}

/// The buttons, or the command bar's commands: id, label and the button's width.
fn button_rows() -> [(&'static str, String, i32); 6] {
    [
        ("back", tr!("back"), 75),
        ("up", tr!("up"), 75),
        ("browse", tr!("browse"), 75),
        ("refresh", tr!("refresh"), 75),
        ("explore", tr!("explore"), 110),
        ("cleanup", tr!("cleanup"), 85),
    ]
}
const SCAN_THREADS: usize = 4;

const CONFIRM: WinId = WinId::named("confirm");
const PICK: WinId = WinId::named("pick");
const CLEANUP: WinId = WinId::named("cleanup");
const CLEAN_CONFIRM: WinId = WinId::named("clean-confirm");
const CLEANED: WinId = WinId::named("cleaned");

/// The rows the list draws: the folder's entries and the icons of each kind.
#[derive(Default)]
struct Lines {
    lines: Vec<Line>,
    folder: Option<Canvas>,
    file: Option<Canvas>,
    drive: Option<Canvas>,
    /// The edge the icons were fetched at; 0 before the first fetch.
    icon_px: i32,
    globs: MimeDb,
    /// Each line's type icon, parallel to `lines`; None for a folder, a mount or a link.
    named: Vec<Option<String>>,
    /// The type icon of a MIME type, picked as Explorer picks it.
    types: HashMap<Option<String>, String>,
    /// Each type icon at `icon_px`.
    pictures: HashMap<String, Option<Canvas>>,
    /// `named` is behind `lines`.
    unnamed: bool,
}

impl Lines {
    /// Names the type icon of each file `lines` holds, fetching the pictures not held yet.
    fn name_types(&mut self, icons: &mut IconCache) {
        if !std::mem::take(&mut self.unnamed) {
            return;
        }
        let (globs, types, pictures) = (&self.globs, &mut self.types, &mut self.pictures);
        let px = self.icon_px;
        self.named = (self.lines.iter())
            .map(|l| {
                if l.kind != Kind::File {
                    return None;
                }
                let mime = globs.mime_of_name(&l.name);
                let name = types.entry(mime).or_insert_with_key(|mime| {
                    let has = |n: &str| icons.has_unread(n);
                    reprisefs::icons::pick_icon(mime.as_deref(), &has)
                });
                if !pictures.contains_key(name) {
                    pictures.insert(name.clone(), icons.get(name, px));
                }
                Some(name.clone())
            })
            .collect();
    }
}

impl Rows for Lines {
    fn len(&self) -> usize {
        self.lines.len()
    }
    fn icon(&self, row: usize) -> Option<&Canvas> {
        let line = self.lines.get(row)?;
        match line.kind {
            Kind::Dir => self.folder.as_ref(),
            Kind::Mount => self.drive.as_ref(),
            _ => (self.named.get(row).and_then(Option::as_ref))
                .and_then(|t| self.pictures.get(t)?.as_ref())
                .or(self.file.as_ref()),
        }
    }
    fn icon_slot(&self, u: TextUnits) -> i32 {
        listview::icon_px(u)
    }
    fn cell(&self, row: usize, col: usize) -> Cow<'_, str> {
        Cow::Owned(self.lines.get(row).map(|l| l.cell(col)).unwrap_or_default())
    }
    fn bar(&self, row: usize, col: usize) -> Option<f64> {
        (col == SHARE).then(|| self.lines.get(row).map_or(0.0, |l| l.share))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Act {
    Open(PathBuf),
    Explore(PathBuf),
    Trash(PathBuf),
    /// A command folded into the command bar's », by its index in [`button_rows`].
    Command(u32),
}

/// A step of Move to Recycle Bin, from its thread.
enum Trashed {
    /// Whether it asks, and whose files go.
    Looked {
        path: PathBuf,
        kind: ConfirmKind,
        confirm: bool,
        others: Others,
    },
    Done(PathBuf, Result<(), String>),
}

struct DiskUsage {
    scan: Option<Scan>,
    /// The folder counted, and when its count started.
    root: PathBuf,
    started: Instant,
    /// The `(total, free)` bytes of the disk `root` is on, once a thread has read them.
    disk: Arc<OnceLock<(u64, u64)>>,
    /// The folder shown, at or under `root`.
    at: PathBuf,
    back: Vec<PathBuf>,
    sort: (Sort, bool),
    list: List<Lines>,
    form: Form,
    /// The command bar standing in for the buttons where the look draws one ([`DiskUsage::adopt`]).
    cmdbar: Bar,
    glass: bool,
    popup: Option<Popup<Act>>,
    confirm: Asks<PathBuf>,
    note: NoticeBox,
    trashed: Option<(Poster<Trashed>, Receiver<Trashed>)>,
    /// The items whose Move to Recycle Bin waits for [`Trashed::Looked`].
    looking: Vec<PathBuf>,
    waker: Option<repriseapp::Waker>,
    trash_icon: Option<Canvas>,
    /// Browse...'s folder dialog while it is up.
    pick: Option<FileDlg>,
    host: Host,
    warning_icon: Option<Canvas>,
    info_icon: Option<Canvas>,
    /// The icon scale `trash_icon`, `warning_icon` and `info_icon` were fetched at.
    icons_scale: i32,
    /// The font and text growth the Size column was last widened for.
    size_fit: Option<(reprisekit::theme::FontConfig, TextUnits)>,
    cleanup: Option<Cleanup>,
    /// The confirm box over Clean Up, with the parts it would remove.
    clean_ask: Asks<Vec<(Part, Found)>>,
    cleaned: Option<(Poster<Msg>, Receiver<Msg>)>,
    /// The box saying what a removal freed and what it could not remove.
    cleaned_box: Asks<()>,
    /// Clean Up opens as the window does (`--cleanup`), with these checked.
    cleanup_at_start: Option<First>,
    /// Counts the Clean Up boxes opened, so a count posted for a closed one is dropped.
    cleanups: u64,
    /// A removal is running: Clean Up stays grey until it ends.
    cleaning: bool,
}

/// The window's form: the buttons, unless a command bar stands in for them, then the path, the
/// status and the disk's space.
fn buttons(bar: bool) -> Vec<Item> {
    let mut x = MARGIN;
    let mut items = Vec::new();
    for (id, label, w) in button_rows().into_iter().filter(|_| !bar) {
        items.push(Item::button(
            id,
            Rect::new(x, MARGIN, w, BUTTON_H),
            &label,
            true,
            false,
        ));
        x += w + 6;
    }
    for (id, y) in LINES {
        items.push(Item::label(id, Rect::new(MARGIN, y, 0, 13), ""));
    }
    items
}

impl DiskUsage {
    fn new(root: PathBuf) -> DiskUsage {
        let columns = columns()
            .into_iter()
            .map(|(t, w, right)| Column {
                right,
                ..Column::new(&t, w)
            })
            .collect();
        let mut list: List<Lines> = List::new(columns);
        list.view.frame = true;
        list.view.sorts = true;
        list.view.rows.globs = reprisefs::apps::mime_globs();
        list.view.sort = Some(model::arrow(Sort::Size, false));
        let mut form = Form::new(buttons(false));
        form.set_focus(None);
        DiskUsage {
            scan: None,
            root: root.clone(),
            started: Instant::now(),
            disk: Arc::default(),
            at: root,
            back: Vec::new(),
            sort: (Sort::Size, false),
            list,
            form,
            cmdbar: Bar::default(),
            glass: false,
            popup: None,
            confirm: Asks::new(CONFIRM),
            note: NoticeBox::default(),
            trashed: None,
            looking: Vec::new(),
            waker: None,
            trash_icon: None,
            pick: None,
            host: Host::default(),
            warning_icon: None,
            info_icon: None,
            icons_scale: 0,
            size_fit: None,
            cleanup: None,
            clean_ask: Asks::new(CLEAN_CONFIRM).over(CLEANUP),
            cleaned: None,
            cleaned_box: Asks::new(CLEANED),
            cleanup_at_start: None,
            cleanups: 0,
            cleaning: false,
        }
    }

    /// Counts `root` afresh, showing it; the last count stops.
    fn rescan(&mut self, root: PathBuf) {
        self.scan = None;
        // Their ids are the last count's.
        self.list.view.rows.lines.clear();
        let Some(waker) = self.waker.clone() else {
            return;
        };
        self.disk = Arc::default();
        let (disk, on, w) = (self.disk.clone(), root.clone(), waker.clone());
        // Off this thread: statvfs hangs on a dead mount.
        std::thread::spawn(move || {
            if let Some(space) = reprisefs::places::statvfs_totals(&on) {
                let _ = disk.set(space);
                w.wake();
            }
        });
        let w = waker.clone();
        self.scan = Some(Scan::start(&root, SCAN_THREADS, move || w.wake()));
        self.started = Instant::now();
        // A folder that does not answer says so once the deadline passes.
        std::thread::spawn(move || {
            std::thread::sleep(reprisefs::deadline::ACTION_DEADLINE);
            waker.wake();
        });
        self.at = root.clone();
        self.root = root;
    }

    /// Shows `path`: a folder under the one counted from its count, any other counted afresh.
    fn go(&mut self, path: PathBuf, remember: bool) {
        if remember && path != self.at {
            self.back.push(self.at.clone());
        }
        // Another drive mounted inside is counted afresh: the count never enters it.
        let inside = (self.scan.as_ref()).is_some_and(|s| {
            let t = s.tree();
            t.find(&path).is_some_and(|id| t.node(id).kind == Kind::Dir)
        });
        if inside {
            self.at = path;
        } else {
            self.rescan(path);
        }
        self.list.view.top = 0;
        self.list.view.selection = Default::default();
    }

    /// Browse...: a folder dialog on the folder shown, which shows the folder picked.
    fn browse(&mut self, ctx: &Ctx) {
        let fields = filedlg::Fields {
            title: tr!("title-browse"),
            accept_label: tr!("ok"),
            mode: DlgMode::Folder,
            multiple: false,
            filters: Vec::new(),
        };
        self.pick = Some(self.host.open(&self.at, fields, ctx.forms().text));
    }

    fn pick_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(dlg) = self.pick.as_mut() else {
            return Reply::none();
        };
        let (text, forms) = (ctx.text.clone(), ctx.forms());
        match self.host.drive(dlg, &ev, &text, &forms, ctx) {
            Driven::Reply(r) => *r,
            Driven::Picked(path) => {
                self.pick = None;
                self.go(path, true);
                self.sync();
                Reply::redraw_all()
            }
            Driven::Cancelled => {
                self.pick = None;
                Reply::redraw_all()
            }
        }
    }

    fn up(&mut self) {
        if let Some(parent) = self.at.parent() {
            self.go(parent.to_path_buf(), true);
        }
    }

    /// Fills the rows, the path and the status from the count so far. A folder the count has not
    /// reached shows no rows; one it ended without gives way to the nearest folder above it.
    fn sync(&mut self) {
        let picked = self.picked().map(|l| l.id);
        let Some(scan) = &self.scan else {
            return;
        };
        let (answered, waited) = (
            scan.answered(),
            self.started.elapsed() >= reprisefs::deadline::ACTION_DEADLINE,
        );
        let t = scan.tree();
        let folder = |p: &Path| t.find(p).filter(|&id| t.node(id).kind == Kind::Dir);
        let mut at = folder(&self.at);
        if at.is_none()
            && t.node(ROOT).done()
            && let Some(up) = self.at.ancestors().find(|p| folder(p).is_some())
        {
            at = folder(up);
            self.at = up.to_path_buf();
            self.list.view.top = 0;
            // Back leaves the folder shown.
            while self.back.last() == Some(&self.at) {
                self.back.pop();
            }
        }
        self.list.view.rows.lines = at.map_or_else(Vec::new, |at| {
            model::lines(&t, at, self.sort.0, self.sort.1)
        });
        self.list.view.rows.unnamed = true;
        let status = model::status(&t, at, answered, waited);
        drop(t);
        let lines = &self.list.view.rows.lines;
        let keep = picked.and_then(|id| lines.iter().position(|l| l.id == id));
        self.list.view.selection = Default::default();
        self.list.view.selection.set_only(keep);
        self.form.set_text("path", &self.at.display().to_string());
        self.form.set_text("status", &status);
        self.form
            .set_text("disk", &model::disk(self.disk.get().copied()));
        self.form.set_enabled("back", !self.back.is_empty());
        self.form.set_enabled("up", self.at.parent().is_some());
        self.form.set_enabled("cleanup", !self.cleaning);
        let live = |id: &str| match id {
            "back" => !self.back.is_empty(),
            "up" => self.at.parent().is_some(),
            "cleanup" => !self.cleaning,
            _ => true,
        };
        let commands = (button_rows().into_iter().enumerate())
            .map(|(i, (id, label, _))| {
                let label = if id == "back" {
                    tr!("commandbar-back")
                } else {
                    label
                };
                (label, i as u32, live(id))
            })
            .collect();
        self.cmdbar.set(commands);
    }

    /// Takes the buttons or the command bar, as `forms`'s look has it; a look switch rebuilds the
    /// form.
    fn adopt(&mut self, forms: &reprisekit::theme::Theme) {
        let glass = cmdbar::shown(forms);
        if glass == self.glass {
            return;
        }
        self.glass = glass;
        self.form = Form::new(buttons(glass));
        self.form.set_focus(None);
        self.cmdbar.blur();
        self.sync();
    }

    /// Stretches the [`LINES`] across the client area, inside the margins, and
    /// widens the Size column to show its words whole once per font and text size.
    fn flow(&mut self, ctx: &Ctx) {
        let w = (ctx.forms().text.within(ctx.size.0) - 2 * MARGIN).max(0);
        for (id, _) in LINES {
            if let Some(it) = self.form.item_mut(id) {
                it.rect.width = w;
            }
        }
        let (fonts, u) = (&ctx.theme.fonts, ctx.theme.text);
        if !matches!(&self.size_fit, Some((f, v)) if f == fonts && *v == u) {
            self.size_fit = Some((fonts.clone(), u));
            let px = fonts.size_px;
            let least = tr!("size-at-least", size = short_size((888 << 20) / 10));
            let need = [tr!("another-drive"), tr!("cannot-be-read"), least]
                .iter()
                .map(|t| listview::cell_width(t, &ctx.text, px, u))
                .fold(0, i32::max);
            let col = &mut self.list.view.columns[model::SIZE];
            col.width = col.width.max(need);
        }
    }

    fn bar_rect(&self, ctx: &Ctx) -> Rect {
        Rect::new(0, 0, ctx.size.0, cmdbar::height(&ctx.forms()))
    }

    fn bar_layout(&self, ctx: &Ctx) -> reprisekit::controls::commandbar::Layout {
        self.cmdbar
            .layout(self.bar_rect(ctx), &ctx.forms(), &ctx.text)
    }

    /// What the command bar asked for.
    fn bar_out(&mut self, out: cmdbar::Out, by_keyboard: bool, ctx: &Ctx) -> Reply {
        match out {
            cmdbar::Out::None | cmdbar::Out::Menu(..) => Reply::none(),
            cmdbar::Out::Redraw => Reply::redraw(),
            cmdbar::Out::Run(i) => self.command(i, ctx),
            cmdbar::Out::More(under) => {
                let rows = (self.cmdbar.folded(&self.bar_layout(ctx)).into_iter())
                    .map(|(row, id)| (row, id.map(Act::Command)))
                    .collect();
                self.popup = Popup::open(rows, under.x, under.bottom(), ctx, by_keyboard);
                if self.popup.is_none() {
                    self.cmdbar.menu_closed();
                }
                Reply::redraw()
            }
        }
    }

    /// The command bar's command `i`, a button's id by its index.
    fn command(&mut self, i: u32, ctx: &Ctx) -> Reply {
        match button_rows().get(i as usize) {
            Some(&(id, ..)) => self.button(id, ctx),
            None => Reply::none(),
        }
    }

    fn picked(&self) -> Option<&Line> {
        self.list
            .selected()
            .and_then(|i| self.list.view.rows.lines.get(i))
    }

    fn picked_path(&self) -> Option<PathBuf> {
        let id = self.picked()?.id;
        Some(self.scan.as_ref()?.tree().path(id))
    }

    fn list_rect(&self, ctx: &Ctx) -> Rect {
        let u = ctx.forms().text;
        let y = u.len(LIST_Y);
        let (w, h) = ctx.size;
        Rect::new(MARGIN, y, (w - 2 * MARGIN).max(0), (h - y - MARGIN).max(0))
    }

    fn act(&mut self, act: Act, ctx: &Ctx) -> Reply {
        match act {
            Act::Open(path) => {
                self.go(path, true);
                self.sync();
                Reply::redraw()
            }
            Act::Explore(path) => explore(&path),
            Act::Trash(path) => self.ask_trash(path),
            Act::Command(i) => self.command(i, ctx),
        }
    }

    fn open_picked(&mut self, ctx: &Ctx) -> Reply {
        match (self.picked().filter(|l| l.opens()), self.picked_path()) {
            (Some(_), Some(path)) => self.act(Act::Open(path), ctx),
            (None, Some(path)) => explore(&path),
            _ => Reply::none(),
        }
    }

    /// Move to Recycle Bin on `path`, asked first ([`Self::ask_binning`]) once a thread looked at
    /// whose files go: unless `[recycle_bin] confirm` is off and all are the user's.
    fn ask_trash(&mut self, path: PathBuf) -> Reply {
        let Some((poster, _)) = &self.trashed else {
            return Reply::none();
        };
        if self.looking.contains(&path) {
            return Reply::none();
        }
        self.looking.push(path.clone());
        let poster = poster.clone();
        let is_dir = self.picked().is_some_and(|l| l.kind == Kind::Dir);
        let kind = ConfirmKind::of(1, is_dir);
        std::thread::spawn(move || {
            let others = reprisefs::owners::others(std::slice::from_ref(&path));
            poster.post(Trashed::Looked {
                path,
                kind,
                confirm: bincap::Policy::load().confirm,
                others,
            });
        });
        Reply::redraw()
    }

    fn ask_binning(&mut self, path: PathBuf, kind: ConfirmKind, others: &Others) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (title, text) = bincap::delete_prompt(kind, &name, 1, false, BinLack::None);
        let text = others.lead(kind, text);
        let buttons = [dlgtemplate::yes(), dlgtemplate::no()];
        let fields = Fields {
            text,
            icon: self.trash_icon.clone(),
            buttons: buttons.iter().map(|b| b.to_string()).collect(),
            default: dlgtemplate::delete_default_index(&buttons, false),
            min_text_h: (kind == ConfirmKind::Folder).then_some(FOLDER_TEXT_H),
            max_w: repriseapp::dialog_max_w(),
            ..Default::default()
        };
        let msg = MsgBox::on_template(title, Template::MessageBox, fields);
        self.confirm.ask(msg, path);
    }

    /// Moves `path` to its Recycle Bin on a thread of its own.
    fn trash(&mut self, path: PathBuf) {
        let Some((poster, _)) = &self.trashed else {
            return;
        };
        let poster = poster.clone();
        std::thread::spawn(move || {
            let done = match reprisefs::trash::Bins::system() {
                Some(bins) => bins.trash(&path).map(|_| ()),
                None => Err(std::io::Error::other(tr!("no-recycle-bin"))),
            };
            let done = done.map_err(|e| reprisefs::dialogops::delete_failed_text(&path, &e));
            poster.post(Trashed::Done(path, done));
        });
    }

    fn wake(&mut self) -> Reply {
        let done: Vec<Trashed> = match &self.trashed {
            Some((_, rx)) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        let mut boxes = false;
        for step in done {
            let (path, result) = match step {
                Trashed::Looked {
                    path,
                    kind,
                    confirm,
                    others,
                } => {
                    self.looking.retain(|p| *p != path);
                    match confirm || others.ask() {
                        true => self.ask_binning(path, kind, &others),
                        false => self.trash(path),
                    }
                    boxes = true;
                    continue;
                }
                Trashed::Done(path, result) => (path, result),
            };
            match result {
                Ok(()) => {
                    if let Some(scan) = &self.scan {
                        let mut t = scan.tree();
                        if let Some(id) = t.find(&path) {
                            t.remove(id);
                        }
                    }
                }
                Err(text) => {
                    log::warn!("disk usage: {text}");
                    let icon = self.warning_icon.clone();
                    self.note.show(&tr!("title-delete-failed"), text, icon);
                }
            }
        }
        boxes |= self.wake_cleanup();
        self.sync();
        match boxes {
            true => Reply::redraw_all(),
            false => Reply::redraw(),
        }
    }

    /// Opens Clean Up on `places` with `first` checked, counting its parts on a thread.
    fn open_cleanup(&mut self, places: Places, first: First) -> Reply {
        let Some((poster, _)) = &self.cleaned else {
            return Reply::none();
        };
        if self.cleanup.is_some() || self.cleaning {
            return Reply::none();
        }
        self.cleanups += 1;
        let post = poster.clone();
        let banded = reprisekit::look::widgets::dialog_banded(&repriseapp::start_forms().paint());
        let c = Cleanup::new(places.clone(), first, self.cleanups, banded);
        cleanup::count(places, self.cleanups, c.stop.clone(), move |m| post.post(m));
        self.cleanup = Some(c);
        Reply::redraw_all()
    }

    /// Takes Clean Up's counts, and a removal's end: the folder is counted again and a box says
    /// what was freed and names what could not go. True when one came.
    fn wake_cleanup(&mut self) -> bool {
        let msgs: Vec<Msg> = match &self.cleaned {
            Some((_, rx)) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        let came = !msgs.is_empty();
        for m in msgs {
            match m {
                Msg::Found(generation, part, found) => {
                    let open = self.cleanup.as_mut();
                    if let Some(c) = open.filter(|c| c.generation == generation) {
                        c.found(part, found);
                    }
                }
                Msg::Cleaned(done) => {
                    self.cleaning = false;
                    self.show_cleaned(&done);
                    let (root, at) = (self.root.clone(), self.at.clone());
                    self.rescan(root);
                    self.at = at;
                }
            }
        }
        came
    }

    /// The box after a removal: what it freed, then each part that failed with the reason.
    fn show_cleaned(&mut self, done: &[cleanup::Cleaned]) {
        let freed = done.iter().map(|c| c.freed).sum();
        let failed: Vec<String> = (done.iter())
            .filter_map(|c| {
                let reason = c.result.as_ref().err()?;
                Some(tr!(
                    "cleanup-failed-row",
                    part = cleanup::name(c.part),
                    reason = reason.as_str()
                ))
            })
            .collect();
        let mut said = Message::from(tr!("cleanup-freed", size = short_size(freed)));
        let (icon, sound) = match failed.is_empty() {
            true => (self.info_icon.clone(), None),
            false => {
                said = (said.then(tr!("cleanup-failed"))).then(Message::list(&failed, 0));
                let warning = repriseapp::sound::Event::Warning;
                (self.warning_icon.clone(), Some(warning))
            }
        };
        let fields = Fields {
            text: said.text,
            lists: said.lists,
            icon,
            buttons: vec![reprisekit::kit_tr!("ok")],
            default: 0,
            max_w: repriseapp::dialog_max_w(),
            ..Default::default()
        };
        let msg = MsgBox::new(tr!("cleanup-title"), fields).sounding(sound);
        self.cleaned_box.ask(msg, ());
    }

    /// The confirm box naming what Clean Up's OK removes.
    fn ask_clean(&mut self) -> Reply {
        let Some(c) = &self.cleanup else {
            return Reply::none();
        };
        let parts = c.picked();
        if parts.is_empty() || !self.clean_ask.is_empty() {
            return Reply::none();
        }
        let buttons = [dlgtemplate::yes(), dlgtemplate::no()];
        let Message { text, lists, .. } = c.confirm_text();
        let fields = Fields {
            text,
            lists,
            shield: [c.shielded(), false, false],
            icon: self.warning_icon.clone(),
            buttons: buttons.iter().map(|b| b.to_string()).collect(),
            default: dlgtemplate::delete_default_index(&buttons, true),
            max_w: repriseapp::dialog_max_w(),
            ..Default::default()
        };
        let msg = MsgBox::on_template(tr!("cleanup-title"), Template::MessageBox, fields);
        self.clean_ask.ask(msg, parts);
        Reply::redraw_all()
    }

    fn cleanup_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if ev == Event::CloseRequest {
            self.cleanup = None;
            self.clean_ask.close();
            return Reply::redraw_all();
        }
        let Some(c) = &mut self.cleanup else {
            return Reply::none();
        };
        let pointed = match &ev {
            Event::Pointer(PointerInput::Motion { x, y }) => c.point(*x, *y, ctx.forms().text),
            _ => false,
        };
        let out = repriseapp::keys::form_input(&mut c.form, &ev, ctx);
        c.sync();
        match out {
            Some(form::Event::Cancel | form::Event::Pressed(cleanup::CANCEL)) => {
                self.cleanup = None;
                Reply::redraw_all()
            }
            Some(form::Event::Default | form::Event::Pressed(cleanup::OK)) => self.ask_clean(),
            Some(form::Event::None) | None if !pointed => Reply::none(),
            Some(_) | None => Reply::redraw(),
        }
    }

    fn clean_confirm_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        match self.clean_ask.event(win, &ev, &ctx.text, &ctx.forms()) {
            Answer::Closed(parts, answer) => self.clean_answered(parts, answer),
            Answer::Redraw => Reply::redraw(),
            Answer::None => Reply::none(),
        }
    }

    /// The confirm box's answer: Yes closes Clean Up and removes `parts`; anything else goes back
    /// to Clean Up.
    fn clean_answered(&mut self, parts: Vec<(Part, Found)>, answer: Option<usize>) -> Reply {
        if answer == Some(0)
            && let (Some(c), Some((poster, _))) = (self.cleanup.take(), &self.cleaned)
        {
            let post = poster.clone();
            self.cleaning = true;
            cleanup::clean(c.places.clone(), parts, move |m| post.post(m));
            self.sync();
        }
        Reply::redraw_all()
    }

    fn draw_cleanup(&self, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
        if let Some(cl) = &self.cleanup {
            let paint = Paint {
                s: 1,
                ..forms.paint()
            };
            form::draw(c, &ctx.text, &paint, &cl.form, true, forms.fonts.size_px);
        }
    }

    fn open_menu(&mut self, x: i32, y: i32, ctx: &Ctx, by_keyboard: bool) -> Reply {
        let (Some(line), Some(path)) = (self.picked().cloned(), self.picked_path()) else {
            return Reply::none();
        };
        let trashable = line.kind != Kind::Mount;
        let rows = vec![
            (
                item(&tr!("menu-open"), line.opens()),
                line.opens().then(|| Act::Open(path.clone())),
            ),
            (
                item(&tr!("menu-explore"), true),
                Some(Act::Explore(path.clone())),
            ),
            (MenuItem::Separator, None),
            (
                item(&tr!("menu-trash"), trashable),
                trashable.then_some(Act::Trash(path)),
            ),
        ];
        self.popup = Popup::open(rows, x, y, ctx, by_keyboard);
        Reply::redraw()
    }

    fn popup_event(&mut self, ev: &Event, ctx: &Ctx) -> Option<Reply> {
        let popup = self.popup.as_mut()?;
        let step = match ev {
            Event::Pointer(PointerInput::Press { x, y, .. }) => popup.press(*x, *y, ctx),
            Event::Pointer(PointerInput::Motion { x, y }) => {
                return Some(match popup.motion(*x, *y, ctx) {
                    true => Reply::redraw(),
                    false => Reply::none(),
                });
            }
            Event::Key(k) => popup.key(k, ctx),
            Event::Focus(false) => Step::Closed,
            _ => return Some(Reply::none()),
        };
        Some(match step {
            Step::Chosen(act) => {
                self.popup = None;
                self.cmdbar.menu_closed();
                match act {
                    Some(a) => self.act(a, ctx),
                    None => Reply::redraw(),
                }
            }
            Step::Closed => {
                self.popup = None;
                self.cmdbar.menu_closed();
                Reply::redraw()
            }
            Step::Redraw => Reply::redraw(),
            Step::None => Reply::none(),
        })
    }

    fn key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let r = self.list_rect(ctx);
        let alt = k.mods.alt;
        let on_list = self.form.focus().is_none() && !self.form.parked();
        Some(match k.sym {
            keysym::BACKSPACE => self.button("back", ctx),
            keysym::LEFT if alt => self.button("back", ctx),
            keysym::UP if alt => self.button("up", ctx),
            keysym::F5 => self.button("refresh", ctx),
            keysym::TAB | keysym::ISO_LEFT_TAB if !k.mods.ctrl && !alt => {
                (self.form).tab_beside_list(k.sym == keysym::ISO_LEFT_TAB || k.mods.shift);
                Reply::redraw()
            }
            keysym::RETURN | keysym::KP_ENTER if on_list => self.open_picked(ctx),
            _ if k.is_delete() => match self.picked_path() {
                Some(p) if self.picked().is_some_and(|l| l.kind != Kind::Mount) => {
                    self.ask_trash(p)
                }
                _ => Reply::none(),
            },
            sym if editmenu::opens(sym, k.mods.shift) => {
                let (x, y) = self.list.menu_anchor(&self.list.layout(r, ctx));
                self.open_menu(x, y, ctx, true)
            }
            _ if alt || !on_list => return None,
            _ => match self.list.key(k, r, ctx) {
                Some(true) => Reply::redraw(),
                Some(false) => Reply::none(),
                None => return None,
            },
        })
    }

    fn button(&mut self, id: &str, ctx: &Ctx) -> Reply {
        match id {
            "browse" => {
                self.browse(ctx);
                return Reply::redraw_all();
            }
            "back" => {
                if let Some(p) = self.back.pop() {
                    self.go(p, false);
                }
            }
            "up" => self.up(),
            "refresh" => {
                let (root, at) = (self.root.clone(), self.at.clone());
                self.rescan(root);
                self.at = at;
            }
            "explore" => return explore(&self.at),
            "cleanup" => return self.open_cleanup(Places::system(), First::Usual),
            _ => return Reply::none(),
        }
        self.sync();
        Reply::redraw()
    }

    /// A press or wheel turn over the list, or the release that clicks a column title; None for
    /// the rest, which the form sees too.
    fn list_pointer(&mut self, ev: &PointerInput, ctx: &Ctx) -> Option<Reply> {
        let r = self.list_rect(ctx);
        let redraw = |b: bool| if b { Reply::redraw() } else { Reply::none() };
        Some(match *ev {
            PointerInput::Press {
                x, y, button, time, ..
            } if r.contains(x, y) => {
                let at = Click {
                    x,
                    y,
                    time,
                    double_ms: ctx.theme.metrics.double_click_ms,
                };
                self.cmdbar.blur();
                match self.list.press(at, button, r, ctx) {
                    Press::Activate(_) => self.open_picked(ctx),
                    Press::Row(_) if button == BTN_RIGHT => self.open_menu(x, y, ctx, false),
                    Press::None => Reply::none(),
                    _ => Reply::redraw(),
                }
            }
            PointerInput::Release { button, .. } if button == BTN_LEFT => {
                let by = model::sort_of(self.list.view.header.held()?)?;
                let released = self.list.release(ctx);
                if released.column.is_none() {
                    return Some(redraw(released.redraw));
                }
                let flipped = self.sort.0 == by && !self.sort.1;
                self.sort = (by, flipped);
                self.list.view.sort = Some(model::arrow(by, flipped));
                self.sync();
                Reply::redraw()
            }
            PointerInput::Scroll { x, y, rows } if r.contains(x, y) => {
                redraw(self.list.wheel(rows, r, ctx))
            }
            PointerInput::ScrollAcross { x, y, cols } if r.contains(x, y) => {
                redraw(self.list.wheel_across(cols, r, ctx))
            }
            _ => return None,
        })
    }

    fn main_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Some(reply) = self.popup_event(&ev, ctx) {
            return reply;
        }
        let mut bar_lit = false;
        match &ev {
            Event::Wake => return self.wake(),
            Event::CloseRequest => {
                self.scan = None;
                return Reply {
                    quit: true,
                    ..Reply::none()
                };
            }
            Event::Resized => {
                let r = self.list_rect(ctx);
                self.list.follow(r, ctx);
                return Reply::redraw();
            }
            Event::Key(k) => {
                if self.glass
                    && let Some(out) = self.cmdbar.window_key(k, &self.bar_layout(ctx))
                {
                    return self.bar_out(out, true, ctx);
                }
                if let Some(reply) = self.key(k, ctx) {
                    return reply;
                }
            }
            Event::Pointer(p) => {
                if self.glass {
                    let (out, lit) = self.cmdbar.window_pointer(p, &self.bar_layout(ctx));
                    if let Some(out) = out {
                        return self.bar_out(out, false, ctx);
                    }
                    bar_lit = lit;
                }
                if let Some(reply) = self.list_pointer(p, ctx) {
                    return reply;
                }
            }
            _ => {}
        }
        // The list follows every motion, release and leave, and the form sees them too: a press
        // on one of its buttons acts on the release, and only while the pointer is still on it.
        let lit = bar_lit
            || match &ev {
                Event::Pointer(p) => {
                    let r = self.list_rect(ctx);
                    self.list.follow_pointer(p, r, ctx).redraw
                }
                _ => false,
            };
        match repriseapp::keys::form_input(&mut self.form, &ev, ctx) {
            Some(form::Event::Pressed(id)) => self.button(id, ctx),
            Some(form::Event::None) | None if !lit => Reply::none(),
            Some(_) | None => Reply::redraw(),
        }
    }

    fn confirm_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        match self.confirm.event(win, &ev, &ctx.text, &ctx.forms()) {
            Answer::Closed(path, answer) => {
                if answer == Some(0) {
                    self.trash(path);
                }
                Reply::redraw_all()
            }
            Answer::Redraw => Reply::redraw(),
            Answer::None => Reply::none(),
        }
    }

    fn load_icons(&mut self, ctx: &mut Ctx) {
        let rows = &mut self.list.view.rows;
        let px = listview::icon_px(ctx.theme.text);
        if rows.icon_px != px {
            rows.icon_px = px;
            rows.folder = ctx.icons.get("folder", px);
            rows.file = ctx.icons.get("text-x-generic", px);
            rows.drive = ctx.icons.get("drive-harddisk", px);
            rows.types.clear();
            rows.pictures.clear();
            rows.unnamed = true;
        }
        rows.name_types(&mut ctx.icons);
        if ctx.icon_scale_moved(&mut self.icons_scale) {
            self.trash_icon = Some(ctx.box_icon(&["user-trash-full"]));
            self.warning_icon = Some(ctx.box_icon(repriseapp::WARNING_ICON));
            self.info_icon = Some(ctx.box_icon(repriseapp::INFO_ICON));
        }
        if let Some(c) = &mut self.cleanup {
            let px = reprisekit::controls::listbox::icon_px(&ctx.forms().controls());
            c.load_icons(&mut ctx.icons, px);
        }
        self.host.icons.prime(&mut ctx.icons);
    }

    fn draw_main(&self, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
        let paint = Paint {
            s: 1,
            ..forms.paint()
        };
        form::draw(c, &ctx.text, &paint, &self.form, true, forms.fonts.size_px);
        if self.glass {
            let l = self.bar_layout(ctx);
            self.cmdbar.draw(c, &ctx.text, &forms, &l);
        }
        self.list.draw(c, self.list_rect(ctx), ctx);
        if let Some(p) = &self.popup {
            p.draw(c, ctx);
        }
    }
}

/// Explorer on folder `path`, or on the folder holding file `path` with it picked.
fn explore(path: &Path) -> Reply {
    let argv: Vec<OsString> = match path.is_dir() {
        true => vec!["reprise-explorer".into(), path.into()],
        false => vec!["reprise-explorer".into(), "--select".into(), path.into()],
    };
    Reply {
        spawn: vec![argv],
        ..Reply::none()
    }
}

impl App for DiskUsage {
    fn title(&self) -> String {
        tr!("name")
    }

    fn app_id(&self) -> String {
        "reprise.diskusage".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        repriseapp::start_forms().text.size(CLIENT)
    }

    fn children(&self) -> Vec<repriseapp::Child> {
        let forms = repriseapp::start_forms();
        let text = repriseapp::start_text();
        let mut out = Vec::new();
        out.extend(self.confirm.child(&text, &forms));
        out.extend(self.note.child(&text, &forms));
        out.extend(self.cleaned_box.child(&text, &forms));
        if let Some(d) = &self.pick {
            out.push(repriseapp::Child {
                id: PICK,
                title: tr!("title-browse"),
                size: d.client(),
                fixed: false,
                modal: true,
            });
        }
        if let Some(c) = &self.cleanup {
            out.push(repriseapp::Child {
                id: CLEANUP,
                title: tr!("cleanup-title"),
                size: forms.text.size(cleanup::client(c.parts.len(), c.banded)),
                fixed: true,
                modal: true,
            });
        }
        out.extend(self.clean_ask.child(&text, &forms));
        out
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.trashed = Some(Poster::channel(waker.clone()));
        self.cleaned = Some(Poster::channel(waker.clone()));
        self.waker = Some(waker);
        let root = self.root.clone();
        self.rescan(root);
        if let Some(first) = self.cleanup_at_start {
            self.open_cleanup(Places::system(), first);
        }
        self.sync();
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.load_icons(ctx);
        self.adopt(&ctx.forms());
        let reply = match win {
            w if self.confirm.owns(w) => self.confirm_event(w, ev, ctx),
            w if self.note.owns(w) => self.note.event(w, &ev, &ctx.text, &ctx.forms()),
            w if self.cleaned_box.owns(w) => {
                match self.cleaned_box.event(w, &ev, &ctx.text, &ctx.forms()) {
                    Answer::Closed(..) => Reply::redraw_all(),
                    Answer::Redraw => Reply::redraw(),
                    Answer::None => Reply::none(),
                }
            }
            PICK => self.pick_event(ev, ctx),
            w if self.clean_ask.owns(w) => self.clean_confirm_event(w, ev, ctx),
            CLEANUP => self.cleanup_event(ev, ctx),
            _ => {
                self.flow(ctx);
                let mut reply = self.main_event(ev, ctx);
                let holds =
                    self.form.focus().is_none() && !self.form.parked() && !self.cmdbar.focused();
                reply.redraw |= self.list.hold_keys(holds);
                reply
            }
        };
        // Rows the event added: the scan's, and Clean Up's caches.
        self.load_icons(ctx);
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        self.adopt(&forms);
        match win {
            w if self.confirm.owns(w) => self.confirm.draw(c, &forms, &ctx.text),
            w if self.note.owns(w) => self.note.draw(c, &forms, &ctx.text),
            w if self.cleaned_box.owns(w) => self.cleaned_box.draw(c, &forms, &ctx.text),
            PICK => {
                if let Some(d) = &self.pick {
                    let (w, h) = d.client();
                    let paint = Paint {
                        s: 1,
                        ..forms.paint()
                    };
                    let r = Rect::new(0, 0, w, h);
                    d.draw(c, &ctx.text, &paint, r, forms.fonts.size_px);
                }
            }
            w if self.clean_ask.owns(w) => self.clean_ask.draw(c, &forms, &ctx.text),
            CLEANUP => self.draw_cleanup(c, ctx),
            _ => {
                self.flow(ctx);
                self.draw_main(c, ctx);
            }
        }
    }
}

impl repriseapp::Extended for DiskUsage {
    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
        match win {
            MAIN => Some((550, 240)),
            PICK => self.pick.as_ref().map(FileDlg::min_client),
            _ => None,
        }
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<repriseapp::FileDrop<'_>> {
        if win != PICK {
            return None;
        }
        Some(repriseapp::FileDrop {
            dlg: self.pick.as_mut()?,
            host: &mut self.host,
        })
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        self.clean_ask.parent(win).or(Some(MAIN))
    }

    fn popup(&mut self, win: WinId, _ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win != MAIN {
            return None;
        }
        self.popup.as_ref()?;
        Some(Box::new(&mut self.popup))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        match win {
            w if self.confirm.owns(w) => self.confirm.access(tree, &ctx.text, &forms),
            w if self.note.owns(w) => self.note.access(tree, &ctx.text, &forms),
            w if self.cleaned_box.owns(w) => self.cleaned_box.access(tree, &ctx.text, &forms),
            PICK => {
                if let Some(d) = &self.pick {
                    let (w, h) = d.client();
                    let r = Rect::new(0, 0, w, h);
                    d.access(tree, r, &ctx.text, forms.fonts.size_px);
                }
            }
            w if self.clean_ask.owns(w) => self.clean_ask.access(tree, &ctx.text, &forms),
            CLEANUP => {
                if let Some(c) = &self.cleanup {
                    repriseapp::oneshot::access_form(&c.form, tree, &ctx.text, forms.fonts.size_px);
                }
            }
            _ => {
                self.adopt(&forms);
                self.flow(ctx);
                let bar = (self.glass)
                    .then(|| {
                        let l = self.bar_layout(ctx);
                        self.cmdbar.access(&l, tree, ACCESS_ROOT)
                    })
                    .flatten();
                let focus = self
                    .form
                    .access(tree, ACCESS_ROOT, &ctx.text, forms.fonts.size_px);
                let lay = self.list.layout(self.list_rect(ctx), ctx);
                let list = self
                    .list
                    .view
                    .access(&lay, tree, ACCESS_ROOT, "usage", &tr!("list"));
                // The list takes no key while the focus is parked: the reader stays on the window.
                let rest = if self.form.parked() {
                    ACCESS_ROOT
                } else {
                    list
                };
                tree.set_focus(bar.or(focus).unwrap_or(rest));
            }
        }
    }
}

/// `reprise-diskusage [--cleanup[=runtimes]] [FOLDER]`: what is checked in the Clean Up that opens
/// over the count, if one does, and the folder when it is absolute.
fn parse_args(args: Vec<OsString>) -> (Option<First>, Option<PathBuf>) {
    let mut args = args.into_iter().peekable();
    let cleanup = match args.peek().and_then(|a| a.to_str()) {
        Some("--cleanup") => Some(First::Usual),
        Some("--cleanup=runtimes") => Some(First::Runtimes),
        _ => None,
    };
    if cleanup.is_some() {
        args.next();
    }
    let root = args.next().map(PathBuf::from).filter(|p| p.is_absolute());
    (cleanup, root)
}

pub fn main(args: Vec<OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let (cleanup_at_start, root) = parse_args(args);
    let root = root
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/"));
    let d = DiskUsage {
        cleanup_at_start,
        ..DiskUsage::new(root)
    };
    repriseapp::run(Box::new(d)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests;
