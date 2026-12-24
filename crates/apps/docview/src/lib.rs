//! Document Viewer: a PDF's pages in one scrolled column, zoomed to the page, to the width or in
//! steps, with page thumbnails and the outline beside them, printed through the shared print
//! path. The file is read and drawn by a confined renderer ([`render`]), never by the viewer.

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
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use client::{DEADLINES, OpenError, PageError, Program};
use menu::menus;
use proto::{Ask, Entry, Password};
use repriseapp::about::AboutBox;
use repriseapp::ctxmenu::Popup;
use repriseapp::filedlg::Host;
use repriseapp::keys::AltArm;
use repriseapp::oneshot::NoticeBox;
use repriseapp::print::Printing;
use repriseapp::recent::Recent;
use repriseapp::{
    App, Child, Ctx, DropForm, Event, Extended, FileDrop, MAIN, Poster, Reply, WinId,
};
use reprisekit::access::Tree;
use reprisekit::controls::explorerbar::ExplorerBar;
use reprisekit::controls::filedlg::{CLIENT, FileDlg};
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
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;
use select::{Copying, Hits, Query, Seek, Selection};
use text::{PageText, Texts};
use turn::Turn;
use view::{Cache, Zoom};
use worker::{Got, Job, Msg, Want, Worker};

/// The name the viewer runs as, and the renderer too.
pub const PROGRAM: &str = "reprise-docview";

const DESKTOP: &str = "reprise-docview.desktop";

const OPEN: WinId = WinId::named("open");
const FIND: WinId = WinId::named("find");
const PASSWORD: WinId = WinId::named("password");

/// What the page area shows while no document is open.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Blank {
    Nothing,
    Opening,
    /// A document whose password is not known: Enter or a click asks for it.
    Locked,
    Failed(String),
}

/// The document open: its pages in points, its outline, its bytes for printing, and the turn
/// its pages show at, which the file never keeps. Its password opens it again for a renderer
/// started later and for printing, and is wiped with it.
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

/// What the sidebar shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Thumbnails,
    Bookmarks,
}

/// The part of the main window with the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Pages,
    /// The command bar, in a look that draws one.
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
    /// Counts opens, so a reply about the last document is dropped.
    generation: u64,
    /// The document opening came from File > Open or a drop: a failure shows in the error box too.
    from_dialog: bool,
    zoom: Zoom,
    /// One page to a row or two.
    spread: Spread,
    /// The page area's scroller, sized to the page column at the zoom in device px.
    pages: ImageView,
    /// Where the column was last laid out, so a zoom keeps the page under its anchor.
    laid: Option<pages::Laid>,
    /// The device point a zoom keeps in place; the view's top middle when `None`.
    anchor: Option<(i32, i32)>,
    /// The page the toolbar and status bar name: the one gone to, or the one filling most of
    /// the view after a scroll.
    current: usize,
    cache: Cache,
    /// Pages the renderer could not draw, until the next open.
    failed: HashSet<u32>,
    worker: Option<Worker<Job>>,
    msgs: Option<Receiver<Msg<Job>>>,
    /// The pictures and texts wanted at the last draw, and the last `seq` taken in.
    wants: Vec<Want<Job>>,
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
    /// The pointer is held from a press on a page, last at this point: it moves the
    /// selection's head.
    selecting: Option<(i32, i32)>,
    /// Presses on the pages, counted into double and triple clicks.
    clicks: ClickCount,
    /// Shift and an arrow moved the selection's end since Shift went down: letting it go offers
    /// the pick as the primary selection.
    keys_picked: bool,
    /// The keys moved the selection's end onto a page whose text is not read yet: the wake that
    /// brings it scrolls to the end.
    follow_head: bool,
    /// A copy waits for the text of a page the selection covers.
    copying: Option<Copying>,
    /// The most text a copy takes, bytes: [`select::COPY_BYTES`], less in tests.
    copy_bytes: usize,
    /// The Find dialog, open beside the main window.
    find: Option<Form>,
    last_find: Query,
    hits: Hits,
    /// A Find Next waiting on pages' text.
    seek: Option<Seek>,
    /// The page whose match the next draw scrolls into view: the main window's size lays the
    /// pages out, and a Find in its own window has only that window's.
    to_reveal: Option<u32>,
    seen: u64,
    bar: Bar,
    /// The File > Menu Bar check: the menu bar stays shown over the command bar.
    menu_kept: bool,
    commands: repriseapp::cmdbar::Bar,
    /// The menu a command opened, each row the menu bar row it stands for.
    command_menu: Option<Popup<(usize, usize)>>,
    tools: toolbar::Tools,
    /// The page number field, in the toolbar or the command bar.
    field: UpDown,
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
    status_bar: bool,
    full: bool,
    back: Option<full::Back>,
    /// Device px per logical px of the main window's last draw.
    scale: i32,
    /// The output's fractional scale the page column lays out at and shows in the window's layer.
    fraction: Option<f64>,
    /// The page view shown in the layer, logical px, while the last draw left it clear.
    layer_at: Option<Rect>,
    /// What the layer shows at the last draw, hashed ([`Extended::layer_key`]).
    layer_key: Option<u64>,
    icons_at: (i32, i32),
    /// Ctrl is held: the wheel zooms.
    ctrl: bool,
    /// Wheel rows not yet a whole notch, for the zoom.
    wheel_rows: RowCarry,
    alt_arm: AltArm,
    error: NoticeBox,
    open: Option<FileDlg>,
    host: Host,
    dialog_text: Rc<TextRenderer>,
    forms: Theme,
    warn_icon: Option<Canvas>,
    info_icon: Option<Canvas>,
    app_icon: Option<Canvas>,
    /// The icon scale the pictures above were fetched at.
    icons_scale: i32,
    about: AboutBox,
    recent: Recent,
    /// Where each document's place is kept; None keeps none.
    places: Option<place::Store>,
    /// The document shown as [`place`] knows it.
    place_key: Option<place::Key>,
    /// The kept page the next draw goes to.
    resume: Option<usize>,
    /// The file and page session restore started the program with ([`PAGE`]): the page the file
    /// opens at.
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
            msgs: None,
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
            menu_kept: false,
            commands: repriseapp::cmdbar::Bar::default(),
            command_menu: None,
            tools: toolbar::Tools::new(),
            field: UpDown::new(1, 1, 1),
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
            status_bar: true,
            full: false,
            scale: 1,
            fraction: None,
            layer_at: None,
            layer_key: None,
            icons_at: (0, 0),
            ctrl: false,
            wheel_rows: RowCarry::default(),
            alt_arm: AltArm::default(),
            error: NoticeBox::default(),
            open: None,
            host: Host::default(),
            dialog_text: repriseapp::start_text(),
            forms: Theme::default(),
            warn_icon: None,
            info_icon: None,
            app_icon: None,
            icons_scale: 0,
            about: AboutBox::default(),
            recent: Recent::at(DESKTOP, None),
            places: None,
            place_key: None,
            resume: None,
            back: None,
            start_at: None,
        };
        v.sync_menus();
        v
    }

    fn title(&self) -> String {
        match self.path.as_deref().and_then(Path::file_name) {
            Some(n) => tr!("window-title", name = n.to_string_lossy().into_owned()),
            None => tr!("name"),
        }
    }

    /// Starts opening `path` in place of the document shown, which stays until `path` opens.
    fn show(&mut self, path: PathBuf) {
        if self.doc.is_none() {
            self.path = Some(path);
            self.load();
            return;
        }
        self.generation += 1;
        self.lock.reset();
        self.wants.clear();
        self.opening = Some(path.clone());
        if let Some(w) = &self.worker {
            w.open(self.generation, path);
        }
    }

    /// The document shown, its pictures and its place, given up for another.
    fn forget(&mut self) {
        self.keep_place();
        self.place_key = None;
        self.resume = None;
        if let Some(b) = &mut self.back {
            b.place = None;
        }
        self.doc = None;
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

    /// Opens `self.path` again from the start: the worker reads it and answers with
    /// [`Msg::Opened`].
    fn load(&mut self) {
        self.generation += 1;
        self.lock.reset();
        self.opening = None;
        self.forget();
        let Some(path) = self.path.clone() else {
            self.blank = Blank::Nothing;
            return;
        };
        self.blank = Blank::Opening;
        if let Some(w) = &self.worker {
            w.open(self.generation, path);
        }
    }

    fn handle(&mut self, msg: Msg<Job>) -> bool {
        match msg {
            Msg::Opened {
                generation,
                doc,
                bytes,
            } => {
                if generation != self.generation {
                    return false;
                }
                if let (Ok(_), Some(w)) = (&doc, &self.worker) {
                    w.took(generation);
                }
                self.opened(doc.map(|d| Doc::new(d.pages, d.outline, bytes.unwrap_or_default())));
            }
            Msg::Drawn {
                generation,
                seq,
                key,
                got,
            } => {
                self.seen = self.seen.max(seq);
                if generation != self.generation {
                    return false;
                }
                match (key, got) {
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
        true
    }

    /// The renderer's answer to the open: the first page shows, or why nothing does. A file that
    /// fails while another document shows says why in a box and leaves that document as it was.
    fn opened(&mut self, doc: Result<Doc, OpenError>) {
        let dialog = std::mem::take(&mut self.from_dialog);
        let replacing = self.opening.take();
        match doc {
            Ok(mut doc) => {
                doc.password = self.lock.opened();
                if let Some(path) = replacing {
                    self.forget();
                    self.path = Some(path);
                }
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
                log::warn!(
                    "open {:?}: {e:?}",
                    replacing.as_ref().or(self.path.as_ref())
                );
                let text = match e {
                    OpenError::NotFound(_) => tr!("not-found"),
                    OpenError::Encrypted => return self.locked(replacing, dialog),
                    OpenError::Unsupported => tr!("unsupported"),
                    OpenError::Unreadable(_) => tr!("unreadable"),
                    OpenError::Lost(_) => tr!("lost"),
                };
                self.lock.reset();
                if replacing.is_some() {
                    self.wants.clear();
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

    /// A picture the renderer drew, or why it could not: a page that fails shows a message in
    /// its place until the next open.
    fn drawn(&mut self, ask: Ask, pixels: Result<Vec<u32>, PageError>) {
        if self.doc.as_ref().is_some_and(|d| d.turn != ask.turn) {
            return;
        }
        match pixels {
            Ok(px) => self
                .cache
                .insert(view::Piece::new(ask.page, ask.scale, ask.rect, px)),
            Err(e) => {
                log::warn!("page {}: {e:?}", ask.page + 1);
                self.failed.insert(ask.page);
            }
        }
    }

    fn drain(&mut self) -> bool {
        let Some(rx) = self.msgs.take() else {
            return false;
        };
        let mut changed = false;
        while let Ok(m) = rx.try_recv() {
            changed |= self.handle(m);
        }
        self.msgs = Some(rx);
        changed
    }

    fn prime(&mut self, ctx: &mut Ctx) {
        self.forms = ctx.forms();
        self.dialog_text = ctx.text.clone();
        if ctx.icon_scale_moved(&mut self.icons_scale) {
            self.warn_icon = Some(ctx.box_icon(repriseapp::WARNING_ICON));
            self.info_icon = Some(ctx.box_icon(repriseapp::INFO_ICON));
            self.app_icon = ctx.icons.get("x-office-document", 32);
        }
        self.host.icons.prime(&mut ctx.icons);
    }

    /// Takes the page and zoom kept for `doc`, just opened from `self.path`; the page the program
    /// was started at goes before the kept one.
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

    /// Keeps the page and zoom of the document shown for when it opens again.
    fn keep_place(&self) {
        if let (Some(store), Some(key), Some(_)) = (&self.places, &self.place_key, &self.doc) {
            store.keep(key, self.resume.unwrap_or(self.current), self.zoom);
        }
    }

    /// Page `page`'s upright size in points, where its text lies.
    fn upright(&self, page: u32) -> (f32, f32) {
        (self.doc.as_ref())
            .and_then(|d| d.pages.get(page as usize).copied())
            .unwrap_or_default()
    }

    fn page_count(&self) -> usize {
        self.doc.as_ref().map_or(0, |d| d.pages.len())
    }
}

/// A scroller over content of the size the host sets, at one device px per px.
fn scroller() -> ImageView {
    let mut v = ImageView::new((1, 1));
    v.zoom = Scroll::Scale(1.0);
    v
}

impl App for Viewer {
    fn title(&self) -> String {
        Viewer::title(self)
    }
    fn app_id(&self) -> String {
        "reprise.docview".into()
    }
    fn initial_size(&self) -> (i32, i32) {
        (800, 600)
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        let (post, rx) = Poster::channel(waker);
        self.worker = Some(Worker::spawn(Program::this(), DEADLINES, post));
        self.msgs = Some(rx);
        self.load();
        repriseapp::Start::Continue
    }

    fn children(&self) -> Vec<Child> {
        let mut kids = Vec::new();
        kids.extend(self.error.child(&self.dialog_text, &self.forms));
        kids.extend(self.printing.children());
        if self.find.is_some() {
            kids.push(Child {
                id: FIND,
                title: reprisekit::kit_tr!("find-title"),
                size: self
                    .forms
                    .text
                    .size(reprisekit::controls::finddlg::FIND_CLIENT),
                fixed: true,
                modal: false,
            });
        }
        if let Some(d) = &self.open {
            kids.push(Child {
                id: OPEN,
                title: tr!("title-open"),
                size: d.client(),
                fixed: false,
                modal: true,
            });
        }
        kids.extend(self.about.child(&self.forms));
        kids.extend(self.password_child());
        kids
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Event::Handoff(h) = &ev {
            self.printing.handoff(h.clone());
        }
        self.prime(ctx);
        if win == MAIN {
            self.fit_field(ctx);
        }
        if win != MAIN {
            self.alt_arm.interrupt();
        }
        let printed = win == MAIN && matches!(ev, Event::Wake) && self.printing.wake();
        let reply = match win {
            w if self.printing.owns(w) => self.print_event(w, ev, ctx),
            w if self.error.owns(w) => self.error.event(w, &ev, &self.dialog_text, &self.forms),
            w if self.about.owns(w) => self.about.event(&ev, &self.dialog_text, &self.forms),
            OPEN => self.open_event(ev, ctx),
            FIND => self.find_event(ev, ctx),
            PASSWORD => self.password_event(ev, ctx),
            _ => self.main_event(ev, ctx),
        };
        let raised = self.raise_password(ctx);
        self.sync_menus();
        if reply.quit {
            self.keep_place();
        }
        Reply {
            redraw_all: reply.redraw_all || printed || raised,
            ..reply
        }
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.dialog_text = ctx.text.clone();
        match win {
            w if self.printing.owns(w) => self.printing.draw(w, c, ctx),
            w if self.error.owns(w) => self.error.draw(c, &self.forms, &self.dialog_text),
            w if self.about.owns(w) => self.about.draw(c, &self.forms, &self.dialog_text),
            FIND => self.draw_find(c),
            PASSWORD => self.draw_password(c, ctx),
            OPEN => {
                if let Some(d) = &self.open {
                    let (w, h) = d.client();
                    let paint = Paint {
                        s: 1,
                        ..self.forms.paint()
                    };
                    d.draw(
                        c,
                        &self.dialog_text,
                        &paint,
                        Rect::new(0, 0, w, h),
                        self.forms.fonts.size_px,
                    );
                }
            }
            _ => self.draw_main(c, ctx),
        }
    }
}

impl Extended for Viewer {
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

    fn tool_window(&self, win: WinId) -> bool {
        win == FIND
    }
    fn follow_fraction(&mut self, win: WinId, scale: Option<f64>) {
        if win == MAIN {
            self.fraction = scale;
        }
    }

    fn layer(&self, win: WinId) -> Option<Rect> {
        (win == MAIN).then_some(self.layer_at).flatten()
    }

    fn draw_layer(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        if win == MAIN {
            self.draw_layer_pages(c, ctx);
        }
    }

    fn layer_key(&self, win: WinId, _: &Ctx) -> Option<u64> {
        (win == MAIN).then_some(self.layer_key).flatten()
    }

    fn follow_scale(&mut self, win: WinId, scale: i32, ctx: &mut Ctx) {
        if win == MAIN {
            self.scale = scale.max(1);
            let at = (
                self.scale,
                reprisekit::controls::toolbar::big_icon(ctx.theme.text),
            );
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
        self.error.parent(win).or(Some(MAIN))
    }

    fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        self.printing.drop_form(win)
    }

    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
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
        Some(FileDrop {
            dlg: self.open.as_mut()?,
            host: &mut self.host,
        })
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let (dt, forms) = (&self.dialog_text, &self.forms);
        match win {
            w if self.printing.owns(w) => self.printing.access(w, tree, ctx),
            w if self.error.owns(w) => self.error.access(tree, dt, forms),
            w if self.about.owns(w) => self.about.access(tree, dt, forms),
            FIND => self.access_find(tree),
            PASSWORD => self.access_password(tree, ctx),
            OPEN => {
                if let Some(d) = &self.open {
                    let (w, h) = d.client();
                    d.access(tree, Rect::new(0, 0, w, h), dt, forms.fonts.size_px);
                }
            }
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
        Some((
            PathBuf::from(path),
            page.parse::<usize>().ok()?.checked_sub(1)?,
        ))
    });
    match paged {
        Some((path, page)) => (path, Some(page)),
        None => (arg.into(), None),
    }
}

/// Runs the program; `args` are the command line after its name: the file to show, alone or
/// after [`PAGE`], `--render` and the renderer's arguments, or [`thumbnail::FLAG`] and its own.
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
    viewer.forms = repriseapp::start_forms();
    viewer.recent = Recent::new(DESKTOP);
    viewer.places = Some(place::Store::session());
    repriseapp::run(Box::new(viewer)).unwrap_or_else(|e| e.exit());
}
