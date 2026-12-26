//! Document Viewer. A confined renderer ([`render`]) reads and draws the PDF, never the viewer.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("docview");

pub mod client;
mod cmdbar;
mod dialogs;
mod fonts;
mod full;
mod input;
mod menu;
mod outline;
mod pages;
mod password;
mod place;
mod print;
pub mod proto;
pub mod render;
mod savecopy;
mod select;
mod sidebar;
mod text;
pub mod thumbnail;
mod toolbar;
pub mod turn;
mod view;
mod window;
mod worker;

#[cfg(test)]
mod fixture;
#[cfg(test)]
mod host_tests;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::ffi::OsString;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use client::{DEADLINES, OpenError, PageError, Program};
use menu::menus;
use proto::{Ask, Entry, Password};
use repriseapp::about::AboutBox;
use repriseapp::asks::Asks;
use repriseapp::ctxmenu::Popup;
use repriseapp::filedlg::Host;
use repriseapp::formscroll;
use repriseapp::keys::AltArm;
use repriseapp::oneshot::{self, NoticeBox};
use repriseapp::print::Printing;
use repriseapp::recent::{MenuFiles, Recent};
use repriseapp::{
    App, Child, Ctx, DropForm, Event, Extended, FileDrop, MAIN, Reader, Reply, Waker, WinId,
};
use reprisekit::access::Tree;
use reprisekit::controls::explorerbar::ExplorerBar;
use reprisekit::controls::filedlg::{CLIENT, FileDlg};
use reprisekit::controls::finddlg::Query;
use reprisekit::controls::form::Form;
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::imageview::{ImageView, Zoom as Scroll};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::menubar::Bar;
use reprisekit::controls::pagecolumn::Spread;
use reprisekit::controls::scrollbar::ThumbDrag;
use reprisekit::controls::treeview::{Style, TreeView};
use reprisekit::controls::updown::UpDown;
use reprisekit::look::Paint;
use reprisekit::pointer::{ClickCount, RowCarry};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::tr;
use select::{Copying, Hits, Seek, Selection};
use text::{PageText, Texts};
use turn::Turn;
use view::{Cache, Zoom};
use worker::{Got, Job, Msg, Worker};

/// The name the viewer runs as, and the renderer too.
pub const PROGRAM: &str = "reprise-docview";

const DESKTOP: &str = "reprise-docview.desktop";

/// Open and Save a Copy.
const OPEN: WinId = WinId::named("open");
const REPLACE: WinId = WinId::named("replace");
const FIND: WinId = WinId::named("find");
const PASSWORD: WinId = WinId::named("password");

#[derive(Clone, Debug, PartialEq, Eq)]
enum Blank {
    Nothing,
    Opening,
    /// A document whose password is not known: Enter or a click asks for it.
    Locked,
    Failed(String),
}

/// The file never keeps `turn`. The password opens it again for a renderer started later and for
/// printing, and is wiped with it.
struct Doc {
    /// Upright, as the renderer reads them and their text lies.
    pages: Vec<(f32, f32)>,
    /// `pages` at `turn`, as they lay out.
    shown: Vec<(f32, f32)>,
    turn: Turn,
    outline: Vec<Entry>,
    bytes: Arc<Vec<u8>>,
    password: Password,
}

impl Doc {
    fn new(pages: Vec<(f32, f32)>, outline: Vec<Entry>, bytes: Arc<Vec<u8>>) -> Doc {
        Doc {
            shown: pages.clone(),
            pages,
            turn: Turn::UP,
            outline,
            bytes,
            password: Password::default(),
        }
    }

    fn set_turn(&mut self, turn: Turn) {
        self.turn = turn;
        self.shown = self.pages.iter().map(|&p| turn.size(p)).collect();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Thumbnails,
    Bookmarks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Pages,
    Commands,
    Field,
    Side,
}

struct Viewer {
    path: Option<PathBuf>,
    /// A file asked for while a document shows: it takes the window only once it opens.
    opening: Option<PathBuf>,
    doc: Option<Doc>,
    blank: Blank,
    lock: password::Lock,
    /// Counts the documents shown, so none has the layer key of the one before.
    generation: u64,
    /// The document opening came from File > Open or a drop: a failure shows in the error box too.
    from_dialog: bool,
    zoom: Zoom,
    spread: Spread,
    /// The page area's scroller, sized to the page column at the zoom in device px.
    pages: ImageView,
    /// Where the column was last laid out, so a zoom keeps the page under its anchor.
    laid: Option<pages::Laid>,
    /// The device point a zoom keeps in place; the view's top middle when `None`.
    anchor: Option<(i32, i32)>,
    /// The page gone to, or the one filling most of the view after a scroll.
    current: usize,
    cache: Cache,
    /// The [`drawing`]s that failed, until a click on their page.
    failed: HashSet<(u32, u32)>,
    /// The document's.
    worker: Option<Worker>,
    /// The one of the file being opened.
    opener: Option<Worker>,
    /// None before [`App::start`].
    waker: Option<Waker>,
    /// The pictures and texts wanted at the last draw.
    wants: Vec<Job>,
    /// Pages' text as read, within [`text::TEXT_BYTES`].
    texts: Texts,
    /// The pages whose text could not be read that a Find Next has read again.
    retried: HashSet<u32>,
    /// The pages in view at the last draw.
    shown: Range<u32>,
    /// The part of each page of `shown` in view at the last draw ([`pages::Frame::in_view`]).
    in_view: Vec<[f32; 4]>,
    /// An assistive technology read the main window's tree at the last draw ([`Ctx::reader`]).
    reader: bool,
    selection: Option<Selection>,
    /// The last point of a press held on a page: it moves the selection's head.
    selecting: Option<(i32, i32)>,
    clicks: ClickCount,
    /// Shift and an arrow moved the selection's end: letting Shift go offers it as the primary one.
    keys_picked: bool,
    /// The selection's end is on a page whose text is not read yet: the wake with it scrolls there.
    follow_head: bool,
    /// A copy waits for the text of a page the selection covers.
    copying: Option<Copying>,
    /// The most text a copy takes, bytes: [`select::COPY_BYTES`], less in tests.
    copy_bytes: usize,
    find: Option<Form>,
    last_find: Query,
    hits: Hits,
    /// A Find Next waiting on pages' text.
    seek: Option<Seek>,
    /// The page whose match the next draw scrolls into view: the main window's size lays the
    /// pages out, and a Find in its own window has only that window's.
    to_reveal: Option<u32>,
    /// The last `seq` of `worker` taken in.
    seen: u64,
    bar: Bar,
    bars: place::Bars,
    commands: repriseapp::cmdbar::Bar,
    /// The menu a command opened, each row the menu bar row it stands for.
    command_menu: Option<Popup<(usize, usize)>>,
    tools: toolbar::Tools,
    field: UpDown,
    field_press: reprisekit::textedit::FieldPress,
    /// The last layout had room for the page field; a narrow command bar leaves it out.
    field_shown: bool,
    focus: Focus,
    side: Option<Side>,
    /// What the sidebar shows when it opens again.
    last_side: Side,
    side_bar: ExplorerBar,
    /// The splitter held: the press's x and the bar's width then.
    side_drag: Option<(i32, i32)>,
    thumbs: ImageView,
    outline: TreeView,
    outline_thumb: ThumbDrag,
    printing: Printing,
    full: bool,
    back: Option<full::Back>,
    /// Device px per logical px of the main window's last draw.
    scale: i32,
    /// The output's fractional scale the page column lays out at and shows in the window's layer.
    fraction: Option<f64>,
    /// The page view shown in the layer, logical px, while the last draw left it clear, and what
    /// it shows, hashed ([`Extended::layer_key`]).
    layer: Option<(Rect, u64)>,
    icons_at: (i32, i32),
    /// Wheel rows not yet a whole notch, for the zoom.
    wheel_rows: RowCarry,
    alt_arm: AltArm,
    error: NoticeBox,
    open: Option<FileDlg>,
    /// Whether Save a Copy may replace the file of this name.
    replace: Asks<PathBuf>,
    saving: Option<savecopy::Saving>,
    /// Why log off waits, for the bus thread.
    holds_log_off: Arc<Mutex<Option<String>>>,
    host: Host,
    about: AboutBox,
    recent: Recent,
    menu_files: MenuFiles,
    /// Where each document's place is kept; None keeps none.
    places: Option<place::Store>,
    place_key: Option<place::Key>,
    /// The kept page the next draw goes to.
    resume: Option<usize>,
    /// From session restore ([`PAGE`]): the page this file opens at.
    start_at: Option<(PathBuf, usize)>,
}

impl Viewer {
    fn new(path: Option<PathBuf>) -> Viewer {
        let mut v = Viewer {
            path: path.map(|p| std::path::absolute(&p).unwrap_or(p)),
            opening: None,
            doc: None,
            blank: Blank::Nothing,
            lock: password::Lock::default(),
            generation: 0,
            from_dialog: false,
            zoom: Zoom::Width,
            spread: Spread::One,
            pages: scroller(),
            laid: None,
            anchor: None,
            current: 0,
            cache: Cache::new(view::CACHE_BYTES),
            failed: HashSet::new(),
            worker: None,
            opener: None,
            waker: None,
            wants: Vec::new(),
            texts: Texts::new(text::TEXT_BYTES),
            retried: HashSet::new(),
            shown: 0..0,
            in_view: Vec::new(),
            reader: false,
            selection: None,
            selecting: None,
            clicks: ClickCount::default(),
            keys_picked: false,
            follow_head: false,
            copying: None,
            copy_bytes: select::COPY_BYTES,
            find: None,
            last_find: Query::default(),
            hits: Hits::default(),
            seek: None,
            to_reveal: None,
            seen: 0,
            bar: Bar::new(menus()),
            bars: place::Bars::default(),
            commands: repriseapp::cmdbar::Bar::default(),
            command_menu: None,
            tools: toolbar::Tools::new(),
            field: UpDown::new(1, 1, 1),
            field_press: Default::default(),
            field_shown: true,
            focus: Focus::Pages,
            side: None,
            last_side: Side::Thumbnails,
            side_bar: ExplorerBar::new(String::new()),
            side_drag: None,
            thumbs: scroller(),
            outline: TreeView::new(Vec::new(), Style::Outline),
            outline_thumb: ThumbDrag::default(),
            printing: Printing::new(&tr!("name")),
            full: false,
            scale: 1,
            fraction: None,
            layer: None,
            icons_at: (0, 0),
            wheel_rows: RowCarry::default(),
            alt_arm: AltArm::default(),
            error: NoticeBox::default(),
            open: None,
            replace: Asks::new(REPLACE),
            saving: None,
            holds_log_off: Arc::default(),
            host: Host::default(),
            about: AboutBox::default(),
            recent: Recent::at(DESKTOP, None),
            menu_files: MenuFiles::new(menu::row::RECENT),
            places: None,
            place_key: None,
            resume: None,
            back: None,
            start_at: None,
        };
        v.sync_menus();
        v
    }

    /// Starts opening `path` in place of the document shown, which stays until `path` opens.
    fn show(&mut self, path: PathBuf) {
        if self.doc.is_none() {
            self.path = Some(path);
            self.load();
            return;
        }
        self.lock.reset();
        self.opening = Some(path.clone());
        self.start_opening(path);
    }

    /// With the password tried last, in place of another open under way. The worker answers with
    /// [`Msg::Opened`].
    fn start_opening(&mut self, path: PathBuf) {
        let tried = self.lock.tried().clone();
        self.opener = (self.waker.clone())
            .map(|waker| Worker::open(Program::this(), DEADLINES, path, tried, waker));
    }

    fn forget(&mut self) {
        self.keep_place();
        self.place_key = None;
        self.resume = None;
        if let Some(b) = &mut self.back {
            b.place = None;
        }
        self.doc = None;
        self.worker = None;
        self.seen = 0;
        self.cache.clear();
        self.failed.clear();
        self.wants.clear();
        self.texts.clear();
        self.retried.clear();
        self.to_reveal = None;
        self.select(None);
        self.selecting = None;
        self.seek = None;
        self.hits = Hits::default();
        self.laid = None;
        self.pages = scroller();
        self.thumbs = scroller();
        self.current = 0;
        self.outline = TreeView::new(Vec::new(), Style::Outline);
    }

    fn load(&mut self) {
        self.lock.reset();
        self.opening = None;
        self.forget();
        let Some(path) = self.path.clone() else {
            self.blank = Blank::Nothing;
            return;
        };
        self.blank = Blank::Opening;
        self.start_opening(path);
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Opened(doc) => {
                self.opened(doc.map(|(d, bytes)| Doc::new(d.pages, d.outline, bytes)));
            }
            Msg::Drawn { seq, job, got } => {
                self.seen = seq;
                match (job, got) {
                    (Job::Draw(ask), Ok(Got::Pixels(px))) => self.drawn(ask, Ok(px)),
                    (Job::Draw(ask), Err(e)) => self.drawn(ask, Err(e)),
                    (Job::Text(page), got) => {
                        let text = match got {
                            Ok(Got::Glyphs(g)) => PageText::new(g),
                            Ok(Got::Pixels(_)) => PageText::default(),
                            Err(e) => {
                                log::warn!("page {} text: {e:?}", page + 1);
                                PageText::unread()
                            }
                        };
                        let keep = self.text_pages();
                        self.texts.insert(page, text, &keep);
                    }
                    (Job::Draw(_), Ok(Got::Glyphs(_))) => {}
                }
            }
        }
    }

    /// A file that fails while another document shows says why in a box and leaves that one be.
    fn opened(&mut self, doc: Result<Doc, OpenError>) {
        let dialog = std::mem::take(&mut self.from_dialog);
        let replacing = self.opening.take();
        let opener = self.opener.take();
        match doc {
            Ok(mut doc) => {
                doc.password = self.lock.opened();
                if let Some(path) = replacing {
                    self.forget();
                    self.path = Some(path);
                }
                self.worker = opener;
                self.generation += 1;
                if let Some(path) = &self.path {
                    self.recent.record(path);
                }
                self.find_place(&doc);
                let count = i32::try_from(doc.pages.len()).unwrap_or(i32::MAX);
                self.field = UpDown::new(1, 1, count.max(1));
                self.outline = sidebar::outline_tree(&doc.outline);
                self.doc = Some(doc);
                self.blank = Blank::Nothing;
            }
            Err(e) => {
                log::warn!("open {:?}: {e:?}", replacing.as_ref().or(self.path.as_ref()));
                let text = match e {
                    OpenError::NotFound(_) => reprisekit::kit_tr!("file-not-found"),
                    OpenError::NotAFile => tr!("not-a-file"),
                    OpenError::TooLarge => {
                        tr!("too-large", size = (worker::MAX_FILE >> 30).to_string())
                    }
                    OpenError::Unread(why) => tr!("unread", why = why),
                    OpenError::Encrypted => return self.locked(replacing, dialog),
                    OpenError::Unsupported => tr!("unsupported"),
                    OpenError::Unreadable(_) => tr!("unreadable"),
                    OpenError::Lost(_) => tr!("lost"),
                };
                self.lock.reset();
                if replacing.is_some() {
                    self.fail(&text);
                    return;
                }
                if dialog {
                    self.fail(&text);
                }
                self.blank = Blank::Failed(text);
            }
        }
        self.sync_menus();
    }

    fn drawn(&mut self, ask: Ask, pixels: Result<Vec<u32>, PageError>) {
        if self.doc.as_ref().is_some_and(|d| d.turn != ask.turn) {
            return;
        }
        match pixels {
            Ok(px) => self.cache.insert(view::Piece::new(ask.page, ask.scale, ask.rect, px)),
            Err(e) => {
                log::warn!("page {}: {e:?}", ask.page + 1);
                self.failed.insert(drawing(ask.page as usize, ask.scale));
            }
        }
    }

    /// True when a worker had an answer.
    fn drain(&mut self) -> bool {
        let mut changed = false;
        let next = |v: &Viewer| {
            [&v.worker, &v.opener].into_iter().flatten().find_map(|w| w.msgs.try_recv().ok())
        };
        while let Some(m) = next(self) {
            self.handle(m);
            changed = true;
        }
        changed
    }

    fn restore(&mut self, kept: place::Store) {
        self.bars = kept.bars();
        self.places = Some(kept);
    }

    /// Makes `change`, for this run and later ones.
    fn keep_bars(&mut self, change: impl FnOnce(&mut place::Bars)) {
        let was = self.bars;
        change(&mut self.bars);
        if let Some(kept) = &self.places {
            kept.keep_bars(was, self.bars);
        }
    }

    /// The page the program was started at goes before the kept one.
    fn find_place(&mut self, doc: &Doc) {
        self.kept_place(doc);
        if let Some((_, page)) =
            (self.start_at.take()).filter(|(path, _)| self.path.as_ref() == Some(path))
        {
            self.resume = Some(page);
        }
    }

    fn kept_place(&mut self, doc: &Doc) {
        let (Some(store), Some(path)) = (&self.places, &self.path) else {
            return;
        };
        self.place_key = store.key(path, doc.bytes.len() as u64);
        if let Some((page, zoom)) = (self.place_key.as_ref()).and_then(|k| store.find(k)) {
            self.zoom = zoom;
            self.resume = Some(page);
        }
    }

    fn keep_place(&self) {
        if let (Some(store), Some(key), Some(_)) = (&self.places, &self.place_key, &self.doc) {
            store.keep(key, self.resume.unwrap_or(self.current), self.zoom);
        }
    }

    /// Page `page`'s upright size in points, where its text lies.
    fn upright(&self, page: u32) -> (f32, f32) {
        (self.doc.as_ref()).and_then(|d| d.pages.get(page as usize).copied()).unwrap_or_default()
    }

    fn page_count(&self) -> usize {
        self.doc.as_ref().map_or(0, |d| d.pages.len())
    }
}

fn drawing(page: usize, scale: f32) -> (u32, u32) {
    (page as u32, scale.to_bits())
}

/// A scroller over content of the size the host sets, at one device px per px.
fn scroller() -> ImageView {
    let mut v = ImageView::new((1, 1));
    v.zoom = Scroll::Scale(1.0);
    v
}

impl App for Viewer {
    fn title(&self) -> String {
        match self.path.as_deref().and_then(Path::file_name) {
            Some(n) => tr!("window-title", name = n.to_string_lossy().into_owned()),
            None => tr!("name"),
        }
    }
    fn app_id(&self) -> String {
        "reprise.docview".into()
    }
    fn initial_size(&self, _ctx: &Ctx) -> (i32, i32) {
        (800, 600)
    }

    fn start(&mut self, waker: Waker) -> repriseapp::Start {
        self.waker = Some(waker);
        self.recent.start();
        self.load();
        repriseapp::Start::Continue
    }

    fn children(&self, ctx: &Ctx) -> Vec<Child> {
        let mut kids = Vec::new();
        kids.extend(self.error.child(ctx));
        kids.extend(self.printing.children(ctx));
        if self.find.is_some() {
            kids.push(Child::sheet(
                FIND,
                reprisekit::kit_tr!("find-title"),
                ctx.form_units().size(reprisekit::controls::finddlg::FIND_CLIENT),
            ));
        }
        if let Some(d) = &self.open {
            kids.push(Child::resizable(OPEN, d.title().into(), d.client()));
        }
        kids.extend(self.replace.child(ctx));
        kids.extend(self.about.child(ctx));
        kids.extend(self.password_child(ctx));
        kids
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Event::Handoff(h) = &ev {
            self.printing.handoff(h.clone());
        }
        if win == MAIN {
            self.fit_field(ctx);
        }
        if self.saving.is_some() && repriseapp::jobbox::is_input(&ev) {
            return Reply::none();
        }
        let woke = win == MAIN && matches!(ev, Event::Wake);
        let changed = woke && (self.printing.wake() | self.recent.wake());
        let saved = woke.then(|| self.copy_woke()).flatten();
        let reply = match win {
            w if self.printing.owns(w) => self.print_event(w, ev, ctx),
            w if self.error.owns(w) => self.error.event(w, &ev, &ctx.text, &ctx.forms()),
            w if self.replace.owns(w) => self.replace_event(w, &ev, ctx),
            w if self.about.owns(w) => self.about.event(&ev, &ctx.text, &ctx.forms()),
            OPEN => self.open_event(ev, ctx),
            FIND => self.find_event(ev, ctx),
            PASSWORD => self.password_event(ev, ctx),
            _ => self.main_event(ev, ctx),
        };
        let reply = reply.and(saved.unwrap_or_default());
        let raised = self.raise_password(ctx);
        self.sync_menus();
        *reprisebus::mutex::lock(&self.holds_log_off) = self.saving_text();
        if reply.quit {
            self.keep_place();
        }
        Reply { redraw_all: reply.redraw_all || changed || raised, ..reply }
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        match win {
            w if self.printing.owns(w) => self.printing.draw(w, c, ctx),
            w if self.error.owns(w) => self.error.draw(c, &ctx.forms(), &ctx.text),
            w if self.replace.owns(w) => self.replace.draw(c, &ctx.forms(), &ctx.text),
            w if self.about.owns(w) => self.about.draw(c, &ctx.forms(), &ctx.text),
            FIND => {
                if let Some(f) = &self.find {
                    oneshot::draw_form(c, f, ctx);
                }
            }
            PASSWORD => self.draw_password(c, ctx),
            _ => self.draw_main(c, ctx),
        }
    }
}

impl Extended for Viewer {
    fn takes_password(&self, win: WinId) -> bool {
        win == PASSWORD && self.lock.takes_password()
    }

    /// A page shown full screen is read or talked over without input.
    fn keeps_awake(&self) -> bool {
        self.full && self.doc.is_some()
    }

    fn reopen(&self, win: WinId) -> Option<String> {
        let path = std::path::absolute(self.path.as_ref().filter(|_| win == MAIN)?).ok()?;
        let path = path.to_str()?;
        let started = self.start_at.as_ref().map(|&(_, page)| page);
        match started.or(self.resume).unwrap_or(self.current) {
            0 => Some(path.to_string()),
            page => Some(format!("{PAGE}{}:{path}", page + 1)),
        }
    }

    fn caption(&self, win: WinId) -> repriseapp::Caption {
        match win {
            FIND => repriseapp::Caption::Tool,
            _ => repriseapp::Caption::Window,
        }
    }
    fn follow_fraction(&mut self, win: WinId, scale: Option<f64>) {
        if win == MAIN {
            self.fraction = scale;
        }
    }

    fn layer(&self, win: WinId) -> Option<Rect> {
        self.layer.filter(|_| win == MAIN).map(|(at, _)| at)
    }

    fn draw_layer(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        if win == MAIN {
            self.draw_layer_pages(c, ctx);
        }
    }

    fn layer_key(&self, win: WinId, _: &Ctx) -> Option<u64> {
        self.layer.filter(|_| win == MAIN).map(|(_, key)| key)
    }

    fn follow_scale(&mut self, win: WinId, scale: i32, ctx: &mut Ctx) {
        if win == MAIN {
            self.scale = scale;
            let at = (self.scale, reprisekit::controls::toolbar::big_icon(ctx.theme.text));
            if self.icons_at != at {
                self.icons_at = at;
                self.build_toolbar(ctx);
            }
        }
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        if self.printing.owns(win) {
            return self.printing.parent(win);
        }
        self.error.parent(win).or_else(|| self.replace.parent(win)).or(Some(MAIN))
    }

    fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        self.printing.drop_form(win)
    }

    fn min_size(&self, win: WinId, _ctx: &Ctx) -> Option<(i32, i32)> {
        (win == OPEN).then(|| self.open.as_ref().map_or(CLIENT, FileDlg::min_client))
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win != MAIN {
            return repriseapp::reader_popup(self, win, ctx);
        }
        if self.bar.open.is_some() {
            return Some(Box::new(&mut self.bar));
        }
        self.command_menu.as_ref()?;
        Some(Box::new(&mut self.command_menu))
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        if win != OPEN {
            return None;
        }
        Some(FileDrop { dlg: self.open.as_mut()?, host: &mut self.host })
    }

    fn reader(&mut self, win: WinId, act: Reader, ctx: &Ctx) -> bool {
        let form = match (win, act) {
            (FIND, _) => self.find.as_mut(),
            (PASSWORD, _) => self.lock.unlock.as_mut().map(|u| &mut u.form),
            (MAIN, Reader::Reveal { row, view: false, .. }) => {
                let bookmarks = self.outline_layout(ctx);
                return bookmarks.is_some_and(|lay| self.outline.reveal(row, &lay));
            }
            _ => return repriseapp::reader_forms(self, win, act, ctx),
        };
        form.is_some_and(|form| formscroll::reader(None, form, act, ctx))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        match win {
            w if self.printing.owns(w) => self.printing.access(w, tree, ctx),
            w if self.error.owns(w) => self.error.access(tree, &ctx.text, &ctx.forms()),
            w if self.replace.owns(w) => self.replace.access(tree, &ctx.text, &ctx.forms()),
            w if self.about.owns(w) => self.about.access(tree, &ctx.text, &ctx.forms()),
            FIND => {
                if let Some(f) = &self.find {
                    oneshot::access_form(f, tree, &ctx.text, ctx.form_units().px(ctx.base_px()));
                }
            }
            PASSWORD => self.access_password(tree, ctx),
            _ => self.access_main(tree, ctx),
        }
    }
}

/// `--page=3:FILE` shows FILE at its page 3, in one argument as session restore gives only one.
const PAGE: &str = "--page=";

/// The file `arg` names and the page, from 0, it asks for.
fn started_with(arg: OsString) -> (PathBuf, Option<usize>) {
    let paged = arg.to_str().and_then(|a| {
        let (page, path) = a.strip_prefix(PAGE)?.split_once(':')?;
        Some((PathBuf::from(path), page.parse::<usize>().ok()?.checked_sub(1)?))
    });
    match paged {
        Some((path, page)) => (path, Some(page)),
        None => (arg.into(), None),
    }
}

/// `args`: a file, alone or after [`PAGE`], or `--render` or [`thumbnail::FLAG`] and its own.
pub fn main(args: Vec<OsString>) {
    if args.first().is_some_and(|a| a == "--render") {
        std::process::exit(render::main(&args[1..]));
    }
    if args.first().is_some_and(|a| a == thumbnail::FLAG) {
        std::process::exit(thumbnail::main(&args[1..]));
    }
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let start = args.into_iter().next().map(started_with);
    let mut viewer = Viewer::new(start.as_ref().map(|(path, _)| path.clone()));
    viewer.start_at = start.and_then(|(path, page)| Some((path, page?)));
    viewer.recent = Recent::new(DESKTOP);
    viewer.restore(place::Store::session());
    let holds = viewer.holds_log_off.clone();
    reprisebus::inhibit::on_query_end(move || reprisebus::mutex::lock(&holds).clone());
    repriseapp::run(Box::new(viewer)).unwrap_or_else(|e| e.exit());
}
