//! Printing for a program: File > Page Setup..., Print Preview... and Print... in modal child
//! windows, and the job sent to CUPS as a PDF, or written to a file through Save as PDF. A
//! program hands its document over whole ([`Doc`]); listing the printers, cutting the document
//! into pages, drawing them at [`DPI`] and sending
//! them all run on threads, so the event loop never waits on cupsd or on drawing. Print Preview
//! shows the pages the job would print, drawn one at a time as they show. A program routes the
//! windows [`Printing::owns`] here and calls [`Printing::wake`] on `Event::Wake`.

pub mod cups;
mod doc;
pub mod http;
pub mod ipp;
pub mod pdf;
mod spool;
mod topdf;

pub use doc::{Doc, JpegFile, PageCopier, PageDrawer, SameFile, TextFont};
pub use topdf::{Saved, follow_saved};

use crate::keys::form_input;
use crate::oneshot::{self, NoticeBox};
use crate::{Child, Ctx, DropForm, Event, PointerInput, Poster, Reply, WinId};
use doc::{Laid, Missed};
use reprisebus::instance::Handoff;
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::pagesetup::{self, PageSetup};
use reprisekit::controls::printdlg::{self, Dest, Dests, NoDest, Range};
use reprisekit::controls::printprefs::{self, Kind, Prefs};
use reprisekit::controls::printpreview::{self, Action, Preview};
use reprisekit::kit_tr;
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const PAGE_SETUP: WinId = WinId::named("pagesetup");
pub const PRINT: WinId = WinId::named("print");
pub const PREVIEW: WinId = WinId::named("printpreview");
/// Printing Preferences, over Print.
pub const PREFS: WinId = WinId::named("printprefs");

/// The Printers folder the Print dialog's Printers... button opens.
const PRINTERS_PROGRAM: &str = "reprise-printers";

/// Device pixels per inch the pages are drawn at.
pub const DPI: i32 = 300;

/// The resolution a picture prints at when it states none: a picture pixel the size of a
/// logical pixel on screen at scale 1.
pub const SCREEN_DPI: u32 = 96;

/// How long the Print dialog looks for driverless printers on the network.
const BROWSE_BUDGET: Duration = Duration::from_secs(2);

/// How long a program that quits waits for jobs still being sent: room to draw a
/// [`printdlg::MAX_PAGES`] job, whose every socket step has its own timeout.
const QUIT_WAIT: Duration = Duration::from_secs(600);

/// The paper the user's locale prints on (LC_ALL, then LC_PAPER, then LANG).
pub fn locale_setup() -> PageSetup {
    let locale = ["LC_ALL", "LC_PAPER", "LANG"]
        .iter()
        .find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()))
        .unwrap_or_default();
    PageSetup::on(pagesetup::paper_for_locale(&locale))
}

enum Open {
    Setup(Form),
    Print {
        form: Form,
        /// Which listing the dialog waits for, so a late one from an earlier opening is dropped.
        ask: u64,
        listed: Option<Box<Listed>>,
        /// `None` until the printers are listed.
        rows: Option<Rows>,
        /// Enter came while the dialog looked for printers: Print goes ahead once they are listed.
        armed: bool,
        /// The job's choices on the printer picked; picking another starts them over.
        prefs: Box<Prefs>,
        /// The Name row `prefs` belong to.
        prefs_at: usize,
        /// Printing Preferences while it is open.
        sheet: Option<Box<Form>>,
    },
    Preview {
        preview: Box<Preview>,
        /// Which layout and pages the window waits for.
        ask: u64,
        laid: Option<Arc<Laid>>,
        /// Asks the drawing thread for a page at a size; dropped, it ends the thread.
        pages: Sender<(u32, (u32, u32))>,
        /// The window's client size when it opens ([`printpreview::open_size`]).
        size: (i32, i32),
    },
}

/// What a row of the Print dialog's Name box prints on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    /// Save as PDF: a file the user names.
    Pdf,
    /// The listed queue at this index.
    Queue(usize),
}

/// The Name box's rows: what each prints on, and how the dialog shows it.
#[derive(Debug)]
struct Rows {
    targets: Vec<Target>,
    dests: Dests,
}

impl Rows {
    /// The listed printers and Save as PDF, which comes first when no queue is the default and
    /// last otherwise; and the row picked at first, the default queue's or Save as PDF. With no
    /// printer listed, Save as PDF's Comment says why; for a `protected` document its Where does,
    /// and the Comment says that the PDF has no password.
    fn of(queues: &Result<cups::Queues, cups::Error>, protected: bool) -> (Rows, usize) {
        let list = queues.as_ref().map_or(&[][..], |q| &q.list);
        let default = (queues.as_ref().ok().and_then(|q| q.default.as_deref()))
            .and_then(|d| list.iter().position(|p| p.name == d));
        let why = match queues {
            Ok(q) if q.list.is_empty() => Some(NoDest::NoneInstalled),
            Ok(_) => None,
            Err(cups::Error::NotRunning) => Some(NoDest::NotRunning),
            Err(_) => Some(NoDest::Unlisted),
        };
        let why = why.map(NoDest::text).unwrap_or_default();
        let (location, info) = match protected {
            true => (why, tr!("print-pdf-no-password")),
            false => (String::new(), why),
        };
        let pdf = Dest {
            name: tr!("print-save-as-pdf"),
            location,
            info,
            ..Default::default()
        };
        let pdf = (Target::Pdf, pdf);
        let mut queues = list
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, d)| (Target::Queue(i), d));
        let rows = match default.and_then(|_| queues.next()) {
            Some(first) => Rows::new(first).with(queues.chain([pdf])),
            None => Rows::new(pdf).with(queues),
        };
        (rows, default.unwrap_or(0))
    }

    fn new((target, dest): (Target, Dest)) -> Rows {
        Rows {
            targets: vec![target],
            dests: Dests::new(dest),
        }
    }

    fn with(mut self, rows: impl Iterator<Item = (Target, Dest)>) -> Rows {
        for (t, d) in rows {
            self.targets.push(t);
            self.dests.push(d);
        }
        self
    }
}

/// A document Save as PDF writes once the file dialog's token is in ([`Printing::handoff`]).
struct ToPdf {
    laid: Arc<Laid>,
    range: Range,
}

/// What the listing thread found: the printers and the document cut into pages.
struct Listed {
    queues: Result<cups::Queues, cups::Error>,
    laid: Arc<Laid>,
}

enum Msg {
    Listed(u64, Box<Listed>),
    /// A job sent or saved, with what it printed blank or left out, or why it was refused.
    Sent(Result<Missed, cups::Error>),
    /// Save as PDF wrote nothing.
    PdfFailed(topdf::Failure),
    /// Save as PDF wrote a file into this folder.
    PdfSaved(PathBuf),
    Laid(u64, Arc<Laid>),
    Page(u64, u32, Canvas),
}

/// What a print dialog asks the program to do.
pub enum Step {
    Reply(Box<Reply>),
    /// Page Setup closed on OK with [`Printing::setup`] changed; a program that keeps it saves it.
    SetupChanged,
}

impl Step {
    fn reply(r: Reply) -> Step {
        Step::Reply(Box::new(r))
    }
}

pub struct Printing {
    pub setup: PageSetup,
    open: Option<Open>,
    errors: NoticeBox,
    /// The program's name, the title of the error boxes.
    title: String,
    /// The title of the document the open Print dialog prints.
    job_title: String,
    warn_icon: Option<Canvas>,
    /// The icon scale `warn_icon` was fetched at.
    icons_scale: i32,
    msgs: Option<(Poster<Msg>, Receiver<Msg>)>,
    asks: u64,
    /// Jobs being drawn or sent, and Save as PDFs being asked or written.
    sending: Vec<Job>,
    /// Jobs sent and Save as PDFs asked whose `Msg::Sent` or `Msg::PdfFailed` has not come in.
    awaiting: usize,
    /// Save as PDF waiting for the token its file dialog takes the focus with.
    to_pdf: Option<ToPdf>,
    /// The token Print asked for, before Save as PDF needs it.
    hand: Option<Handoff>,
    /// The folder of the document printed ([`Printing::from_file`]), where Save as PDF opens
    /// before a PDF was saved.
    folder: Option<PathBuf>,
    /// The folder Save as PDF last wrote a file into, kept while the program runs.
    last_pdf: Option<PathBuf>,
    /// The main window's xdg-foreign handle, which Save as PDF's dialog opens modal to.
    main_handle: Option<String>,
    /// The forms theme and font of the last event or draw, for [`Printing::children`].
    forms: Theme,
    text: Rc<TextRenderer>,
    /// What Page Setup offers past the margins.
    kind: pagesetup::Kind,
    /// Device px per logical px of the preview's last draw.
    preview_scale: i32,
}

impl Printing {
    /// Printing for the program called `title`, on the paper of the user's locale.
    pub fn new(title: &str) -> Printing {
        Printing {
            setup: locale_setup(),
            open: None,
            errors: NoticeBox::new(WinId::named("printerror")),
            title: title.into(),
            job_title: String::new(),
            warn_icon: None,
            icons_scale: 0,
            msgs: None,
            asks: 0,
            sending: Vec::new(),
            awaiting: 0,
            to_pdf: None,
            hand: None,
            folder: None,
            last_pdf: None,
            main_handle: None,
            forms: crate::start_forms(),
            text: crate::start_text(),
            kind: pagesetup::Kind::Picture,
            preview_scale: 1,
        }
    }

    /// Page Setup with Header and Footer boxes, for a program that prints text; else it offers
    /// a picture's scaling.
    pub fn with_headers(mut self) -> Printing {
        self.kind = pagesetup::Kind::Text;
        self
    }

    /// Open Page Setup on [`Printing::setup`].
    pub fn page_setup(&mut self, ctx: &Ctx) {
        self.follow_forms(ctx);
        self.open = Some(Open::Setup(pagesetup::form(&self.setup, self.kind)));
    }

    /// The document printed is the file at `path`: Save as PDF opens in its folder.
    pub fn from_file(&mut self, path: Option<&Path>) {
        let path = path.and_then(|p| std::path::absolute(p).ok());
        self.folder = path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
    }

    /// Open Print for `doc`, titled `title` in the print queue. The dialog looks for printers
    /// while a thread lists them and cuts `doc` into pages.
    pub fn print(&mut self, doc: Doc, title: &str, ctx: &Ctx) {
        let setup = self.setup.clone();
        let named = title.to_string();
        self.print_laid(title, ctx, move || Arc::new(Laid::new(doc, setup, &named)));
    }

    /// Open Print for the document `lay` cuts into pages on the listing thread.
    fn print_laid(
        &mut self,
        title: &str,
        ctx: &Ctx,
        lay: impl FnOnce() -> Arc<Laid> + Send + 'static,
    ) {
        self.follow_forms(ctx);
        self.asks += 1;
        let ask = self.asks;
        self.job_title = title.into();
        self.hand = None;
        ctx.export_main();
        self.open = Some(Open::Print {
            form: printdlg::form(None, 0, 1),
            ask,
            listed: None,
            rows: None,
            armed: false,
            prefs: Box::default(),
            prefs_at: 0,
            sheet: None,
        });
        let poster = self.poster(ctx);
        std::thread::spawn(move || {
            let browsing = std::thread::spawn(|| {
                use reprisebus::avahi::{IPP_TYPES, UNSPEC, browse};
                browse(&IPP_TYPES, UNSPEC, BROWSE_BUDGET)
            });
            let mut queues = cups::queues(&http::Server::find(), &login_name());
            let laid = lay();
            if let Ok(q) = &mut queues
                && let Ok(found) = browsing.join()
            {
                q.add_driverless(&found);
            }
            poster.post(Msg::Listed(ask, Box::new(Listed { queues, laid })));
        });
    }

    /// Open Print Preview for `doc`, titled `title` should it be printed from there. A thread
    /// cuts `doc` into pages as Print does, then draws each page the window shows.
    pub fn preview(&mut self, doc: Doc, title: &str, ctx: &Ctx) {
        self.preview_at(doc, title, 0, ctx);
    }

    /// [`Printing::preview`] opened on sheet `page` (from 0), or the last when there are fewer.
    pub fn preview_at(&mut self, doc: Doc, title: &str, page: u32, ctx: &Ctx) {
        self.follow_forms(ctx);
        self.asks += 1;
        let ask = self.asks;
        self.job_title = title.into();
        let (pages, wanted) = std::sync::mpsc::channel();
        let mut preview = Box::new(Preview::new(self.setup.size()));
        preview.page = page;
        let size = printpreview::open_size(preview.paper, self.forms.text, ctx.output_size);
        self.open = Some(Open::Preview {
            preview,
            ask,
            laid: None,
            pages,
            size,
        });
        let poster = self.poster(ctx);
        let setup = self.setup.clone();
        let title = title.to_string();
        std::thread::spawn(move || {
            let laid = Arc::new(Laid::new(doc, setup, &title));
            poster.post(Msg::Laid(ask, laid.clone()));
            draw_pages(&laid, &wanted, |page, c| {
                poster.post(Msg::Page(ask, page, c))
            });
        });
    }

    fn poster(&mut self, ctx: &Ctx) -> Poster<Msg> {
        let (poster, _) = self
            .msgs
            .get_or_insert_with(|| Poster::channel(ctx.wake.clone()));
        poster.clone()
    }

    /// Whether `win` is a print dialog's or one of its error boxes'.
    pub fn owns(&self, win: WinId) -> bool {
        self.errors.owns(win) || self.dialog(win).is_some()
    }

    /// No dialog or box is up and no job or Save as PDF is still to be answered, so a program
    /// started only to print may end.
    pub fn idle(&self) -> bool {
        self.open.is_none()
            && !self.errors.is_shown()
            && self.to_pdf.is_none()
            && self.awaiting == 0
    }

    /// The window `win` covers: a box covers the dialog it was raised over, Printing Preferences
    /// covers Print, a dialog the main window.
    pub fn parent(&self, win: WinId) -> Option<WinId> {
        if win == PREFS {
            return Some(PRINT);
        }
        match self.errors.parent(win) {
            Some(p) if self.dialog(p).is_some() => Some(p),
            _ => Some(crate::MAIN),
        }
    }

    fn dialog(&self, win: WinId) -> Option<&Form> {
        match (&self.open, win) {
            (Some(Open::Setup(f)), PAGE_SETUP) => Some(f),
            (Some(Open::Print { form, .. }), PRINT) => Some(form),
            (Some(Open::Print { sheet: Some(s), .. }), PREFS) => Some(&**s),
            (Some(Open::Preview { preview, .. }), PREVIEW) => Some(&preview.form),
            _ => None,
        }
    }

    fn dialog_mut(&mut self, win: WinId) -> Option<&mut Form> {
        match (&mut self.open, win) {
            (Some(Open::Setup(f)), PAGE_SETUP) => Some(f),
            (Some(Open::Print { form, .. }), PRINT) => Some(form),
            (Some(Open::Print { sheet: Some(s), .. }), PREFS) => Some(&mut **s),
            (Some(Open::Preview { preview, .. }), PREVIEW) => Some(&mut preview.form),
            _ => None,
        }
    }

    pub fn children(&self) -> Vec<Child> {
        let units = self.forms.text;
        let mut kids: Vec<Child> = match &self.open {
            Some(Open::Setup(_)) => vec![Child {
                id: PAGE_SETUP,
                title: kit_tr!("pagesetup-title"),
                size: units.size(pagesetup::CLIENT),
                fixed: true,
                modal: true,
            }],
            Some(Open::Print { sheet, .. }) => {
                let mut kids = vec![Child {
                    id: PRINT,
                    title: kit_tr!("printdlg-title"),
                    size: units.size(printdlg::CLIENT),
                    fixed: true,
                    modal: true,
                }];
                if sheet.is_some() {
                    kids.push(Child {
                        id: PREFS,
                        title: kit_tr!("printprefs-title"),
                        size: units.size(printprefs::CLIENT),
                        fixed: true,
                        modal: true,
                    });
                }
                kids
            }
            Some(Open::Preview { size, .. }) => vec![Child {
                id: PREVIEW,
                title: kit_tr!("printpreview-title"),
                size: *size,
                fixed: false,
                modal: true,
            }],
            None => Vec::new(),
        };
        kids.extend(self.errors.child(&self.text, &self.forms));
        kids
    }

    fn follow_forms(&mut self, ctx: &Ctx) {
        self.main_handle.clone_from(&ctx.main_handle);
        self.forms = ctx.forms();
        self.text = ctx.text.clone();
    }

    fn follow(&mut self, ctx: &mut Ctx) {
        self.follow_forms(ctx);
        if ctx.icon_scale_moved(&mut self.icons_scale) {
            self.warn_icon = Some(ctx.box_icon(crate::WARNING_ICON));
        }
    }

    fn close(&mut self) {
        self.open = None;
        self.errors
            .withdraw(|w| w == PAGE_SETUP || w == PRINT || w == PREVIEW || w == PREFS);
    }

    fn refuse(&mut self, over: WinId, text: String) {
        let icon = self.warn_icon.clone();
        self.errors.show_over(over, &self.title, text, icon);
    }

    pub fn event(&mut self, win: WinId, ev: &Event, ctx: &mut Ctx) -> Step {
        self.follow(ctx);
        if self.errors.owns(win) {
            return Step::reply(self.errors.event(win, ev, &self.text, &self.forms));
        }
        if win == PREFS && matches!(ev, Event::CloseRequest) {
            return self.prefs_closed(None);
        }
        if matches!(ev, Event::CloseRequest) {
            self.close();
            return Step::reply(Reply::redraw_all());
        }
        if win == PREVIEW {
            return self.preview_event(ev, ctx);
        }
        let Some(f) = self.dialog_mut(win) else {
            return Step::reply(Reply::none());
        };
        let Some(out) = form_input(f, ev, ctx) else {
            return Step::reply(Reply::none());
        };
        match (win, out) {
            (PREFS, form::Event::Cancel | form::Event::Pressed(printprefs::CANCEL)) => {
                self.prefs_closed(None)
            }
            (PREFS, form::Event::Default | form::Event::Pressed(printprefs::OK)) => {
                let sheet = self.dialog(PREFS).cloned();
                self.prefs_closed(sheet.as_ref())
            }
            (_, form::Event::Cancel | form::Event::Pressed(pagesetup::CANCEL)) => {
                self.close();
                Step::reply(Reply::redraw_all())
            }
            (PAGE_SETUP, form::Event::Default | form::Event::Pressed(pagesetup::OK)) => {
                self.setup_ok()
            }
            (PRINT, form::Event::Default | form::Event::Pressed(printdlg::PRINT)) => {
                let poster = self.poster(ctx);
                self.print_ok(poster)
            }
            // The list is read once per dialog, so a printer added there shows at the next Print.
            (PRINT, form::Event::Pressed(printdlg::PRINTERS)) => {
                self.close();
                Step::reply(Reply {
                    spawn: vec![vec![PRINTERS_PROGRAM.into()]],
                    ..Reply::redraw_all()
                })
            }
            (PRINT, form::Event::Pressed(printdlg::PREFS)) => {
                if let Some(Open::Print { prefs, sheet, .. }) = &mut self.open {
                    *sheet = Some(Box::new(prefs.form()));
                }
                Step::reply(Reply::redraw_all())
            }
            (PRINT, form::Event::Changed(id)) => {
                if let Some(Open::Print {
                    form,
                    rows: Some(rows),
                    prefs,
                    prefs_at,
                    ..
                }) = &mut self.open
                {
                    printdlg::changed(form, &rows.dests, id);
                    let at = form.combo_selected(printdlg::PRINTER).unwrap_or(0);
                    if at != *prefs_at {
                        **prefs = prefs_on(&rows.dests, at);
                        *prefs_at = at;
                    }
                }
                Step::reply(Reply::redraw())
            }
            (_, form::Event::None) => Step::reply(Reply::none()),
            _ => Step::reply(Reply::redraw()),
        }
    }

    /// Printing Preferences closed, keeping the choices on `ok`'s sheet.
    fn prefs_closed(&mut self, ok: Option<&Form>) -> Step {
        if let Some(Open::Print { prefs, sheet, .. }) = &mut self.open {
            if let Some(f) = ok {
                prefs.ok(f);
            }
            *sheet = None;
        }
        Step::reply(Reply::redraw_all())
    }

    /// The preview's own keys and its page's box first, then its buttons.
    fn preview_event(&mut self, ev: &Event, ctx: &mut Ctx) -> Step {
        let Some(lay) = self.preview_layout(ctx) else {
            return Step::reply(Reply::none());
        };
        let Some(Open::Preview { preview, .. }) = &mut self.open else {
            return Step::reply(Reply::none());
        };
        let action = match ev {
            Event::Key(k) if !k.mods.alt => preview.key(k.sym, k.mods.ctrl, &lay),
            Event::Pointer(p) => match *p {
                PointerInput::Press { x, y, .. }
                    if printpreview::hit(&lay, x, y) == printpreview::Part::Page =>
                {
                    Some(redraw(preview.press(x, y, &lay)))
                }
                PointerInput::Motion { x, y } if preview.dragging() => {
                    Some(redraw(preview.motion(x, y, &lay)))
                }
                PointerInput::Scroll { rows, .. } => Some(redraw(preview.wheel(rows, false, &lay))),
                PointerInput::ScrollAcross { cols, .. } => {
                    Some(redraw(preview.wheel(cols, true, &lay)))
                }
                PointerInput::Release { .. } | PointerInput::Leave => {
                    let view = preview.release() | preview.leave();
                    Some(buttons(preview, ev, ctx, view))
                }
                PointerInput::Motion { x, y } => {
                    let view = preview.motion(x, y, &lay);
                    Some(buttons(preview, ev, ctx, view))
                }
                _ => None,
            },
            Event::Resized => Some(Action::Redraw),
            _ => None,
        };
        let action = action.unwrap_or_else(|| buttons(preview, ev, ctx, false));
        match action {
            Action::Redraw => Step::reply(Reply::redraw()),
            Action::None => Step::reply(Reply::none()),
            Action::Close => {
                self.close();
                Step::reply(Reply::redraw_all())
            }
            Action::Print => self.print_previewed(ctx),
        }
    }

    /// The preview's layout in its window at the last draw's scale.
    fn preview_layout(&self, ctx: &Ctx) -> Option<printpreview::Layout> {
        let Some(Open::Preview { preview, .. }) = &self.open else {
            return None;
        };
        let forms = ctx.forms();
        let r = Rect::new(0, 0, ctx.size.0, ctx.size.1);
        let (s, units) = (self.preview_scale, forms.text);
        Some(printpreview::layout(
            preview,
            r,
            s,
            units,
            &forms.controls(),
        ))
    }

    /// Print... in the preview: Print opens on the pages the preview showed.
    fn print_previewed(&mut self, ctx: &Ctx) -> Step {
        let Some(Open::Preview { laid: Some(l), .. }) = &self.open else {
            return Step::reply(Reply::none());
        };
        let laid = l.clone();
        let title = self.job_title.clone();
        self.close();
        self.print_laid(&title, ctx, move || laid);
        Step::reply(Reply::redraw_all())
    }

    fn setup_ok(&mut self) -> Step {
        let Some(Open::Setup(f)) = &mut self.open else {
            return Step::reply(Reply::none());
        };
        match pagesetup::read(f) {
            Ok(s) => {
                self.setup = s;
                self.close();
                Step::SetupChanged
            }
            Err(r) => {
                pagesetup::refused(f, r);
                self.refuse(PAGE_SETUP, r.text());
                Step::reply(Reply::redraw_all())
            }
        }
    }

    /// Print on the picked printer, or Save as PDF; before the printers are listed, Print waits
    /// for them. Each asks for a token, which Save as PDF's file dialog takes the focus with.
    fn print_ok(&mut self, poster: Poster<Msg>) -> Step {
        let handed = |r: Reply| Step::reply(Reply { handoffs: 1, ..r });
        let Some(Open::Print {
            form,
            listed,
            rows,
            armed,
            prefs,
            ..
        }) = &mut self.open
        else {
            return Step::reply(Reply::none());
        };
        let asks = prefs.changes();
        let Some(listed) = listed else {
            *armed = true;
            return handed(Reply::none());
        };
        let choice = match printdlg::read(form, listed.laid.pages()) {
            Ok(c) => c,
            Err(r) => {
                printdlg::refused(form);
                self.refuse(PRINT, r.text());
                return Step::reply(Reply::redraw_all());
            }
        };
        let at = match rows.as_ref().and_then(|r| r.targets.get(choice.dest)) {
            Some(Target::Queue(i)) => *i,
            Some(Target::Pdf) => {
                let laid = listed.laid.clone();
                self.close();
                self.to_pdf = Some(ToPdf {
                    laid,
                    range: choice.range,
                });
                self.save_pdf(poster);
                return handed(Reply::redraw_all());
            }
            None => return Step::reply(Reply::none()),
        };
        let Some(dest) = listed.queues.as_ref().ok().and_then(|q| q.list.get(at)) else {
            return Step::reply(Reply::none());
        };
        let queue = dest.name.clone();
        let driverless =
            (listed.queues.as_ref().ok()).and_then(|q| q.driverless.get(&queue).cloned());
        let Some(Open::Print {
            listed: Some(listed),
            ..
        }) = self.open.take()
        else {
            return Step::reply(Reply::none());
        };
        self.close();
        let job = JobAsks {
            title: self.job_title.clone(),
            copies: choice.copies,
            asks,
        };
        let unheld = Arc::new(AtomicBool::new(false));
        let flag = unheld.clone();
        let handle = std::thread::spawn(move || {
            let failed = |why| Msg::Sent(Err(cups::Error::Spool(why)));
            answer(&poster, failed, || {
                let sent = send(
                    &http::Server::find(),
                    &listed.laid,
                    choice.range,
                    &queue,
                    driverless,
                    job,
                    &flag,
                );
                match &sent {
                    Ok((Some(id), _)) => log::info!("print: job {id} on {queue}"),
                    Ok((None, _)) => log::info!("print: nothing to send to {queue}"),
                    Err(e) => log::warn!("print: {queue} refused the job: {e:?}"),
                }
                Msg::Sent(sent.map(|(_, missed)| missed))
            });
        });
        self.sending.push(Job { handle, unheld });
        self.awaiting += 1;
        Step::reply(Reply::redraw_all())
    }

    /// Takes `Event::Handoff`, the token Print asked for: Save as PDF's file dialog opens with it.
    pub fn handoff(&mut self, h: Handoff) {
        self.hand = Some(h);
        if let Some((poster, _)) = &self.msgs {
            let poster = poster.clone();
            self.save_pdf(poster);
        }
    }

    /// Once both the document and the token are in, asks where on a thread, writes the PDF there
    /// and shows its balloon.
    fn save_pdf(&mut self, poster: Poster<Msg>) {
        if self.to_pdf.is_none() || self.hand.is_none() {
            return;
        }
        let (Some(ToPdf { laid, range }), Some(hand)) = (self.to_pdf.take(), self.hand.take())
        else {
            return;
        };
        let (title, app) = (self.job_title.clone(), self.title.clone());
        let (last, folder, parent) = (
            self.last_pdf.clone(),
            self.folder.clone(),
            self.main_handle.clone(),
        );
        let name = title.clone();
        let ask = move || {
            // Stats the folders, which blocks on a stalled network mount.
            let start = topdf::start_folder(last.as_deref(), folder.as_deref());
            topdf::ask(&topdf::input(&title, start, parent), &hand)
        };
        let announce = move |path: &Path| topdf::announce(&app, &name, path);
        self.write_pdf(poster, ToPdf { laid, range }, ask, announce);
    }

    /// `pdf` written on a thread to the file `ask` gives, then shown by `announce`. A quit waits
    /// for it once `ask` has answered.
    fn write_pdf(
        &mut self,
        poster: Poster<Msg>,
        pdf: ToPdf,
        ask: impl FnOnce() -> Result<Option<PathBuf>, topdf::Failure> + Send + 'static,
        announce: impl FnOnce(&Path) + Send + 'static,
    ) {
        let unheld = Arc::new(AtomicBool::new(true));
        let flag = unheld.clone();
        let handle = std::thread::spawn(move || {
            let failed = |why| Msg::PdfFailed(topdf::Failure::Write(why));
            answer(&poster, failed, || {
                let path = match ask() {
                    Ok(Some(path)) => path,
                    Ok(None) => return Msg::Sent(Ok(Missed::default())),
                    Err(e) => return Msg::PdfFailed(e),
                };
                flag.store(false, Ordering::Relaxed);
                match topdf::write(&pdf.laid, pdf.range, &path) {
                    Ok(missed) if missed.nothing => Msg::Sent(Ok(missed)),
                    Ok(missed) => {
                        log::info!("print: saved {}", path.display());
                        if let Some(dir) = path.parent() {
                            poster.post(Msg::PdfSaved(dir.to_path_buf()));
                        }
                        // The answer comes once the balloon's helper is started: a process
                        // started only to print (reprise-explorer --print) ends on it.
                        announce(&path);
                        Msg::Sent(Ok(missed))
                    }
                    Err(e) => {
                        log::warn!("print: {}: {e}", path.display());
                        Msg::PdfFailed(topdf::Failure::Write(e.to_string()))
                    }
                }
            });
        });
        self.sending.push(Job { handle, unheld });
        self.awaiting += 1;
    }

    /// On `Event::Wake`: fills an open Print dialog with the printers listed, and shows why a
    /// job sent was refused. Whether anything changed on screen; a program goes on with its
    /// own wake handling either way.
    pub fn wake(&mut self) -> bool {
        self.sending.retain(|j| !j.handle.is_finished());
        let Some((_, rx)) = &self.msgs else {
            return false;
        };
        let msgs: Vec<Msg> = rx.try_iter().collect();
        let mut changed = false;
        for m in msgs {
            if matches!(m, Msg::Sent(_) | Msg::PdfFailed(_)) {
                self.awaiting = self.awaiting.saturating_sub(1);
            }
            changed |= match m {
                Msg::Listed(ask, l) => self.listed(ask, l),
                Msg::Laid(ask, l) => self.preview_laid(ask, l),
                Msg::Page(ask, page, c) => match &mut self.open {
                    Some(Open::Preview {
                        preview, ask: a, ..
                    }) if *a == ask => {
                        preview.show(page, c);
                        true
                    }
                    _ => false,
                },
                Msg::Sent(Ok(missed)) if missed == Missed::default() => false,
                Msg::Sent(Ok(missed)) => {
                    let icon = self.warn_icon.clone();
                    let text = missed_text(&missed);
                    self.errors.show(&self.title, text, icon);
                    true
                }
                Msg::Sent(Err(e)) => {
                    let icon = self.warn_icon.clone();
                    let text = tr!("print-failed", why = e.text());
                    self.errors.show(&self.title, text, icon);
                    true
                }
                Msg::PdfSaved(dir) => {
                    self.last_pdf = Some(dir);
                    false
                }
                Msg::PdfFailed(why) => {
                    let icon = self.warn_icon.clone();
                    let text = why.text();
                    self.errors.show(&self.title, text, icon);
                    true
                }
            };
        }
        changed
    }

    fn preview_laid(&mut self, ask: u64, l: Arc<Laid>) -> bool {
        let Some(Open::Preview {
            preview,
            ask: waiting,
            laid,
            ..
        }) = &mut self.open
        else {
            return false;
        };
        if *waiting != ask {
            return false;
        }
        preview.laid(l.pages());
        *laid = Some(l);
        true
    }

    /// Fills the dialog waiting for listing `ask`, and prints when Enter came while it looked.
    fn listed(&mut self, ask: u64, l: Box<Listed>) -> bool {
        let Some(Open::Print {
            form,
            ask: waiting,
            listed,
            rows,
            armed,
            prefs,
            prefs_at,
            ..
        }) = &mut self.open
        else {
            return false;
        };
        if *waiting != ask {
            return false;
        }
        if let Err(e) = &l.queues {
            log::info!("print: no printers listed: {e:?}");
        }
        let (listing, at) = Rows::of(&l.queues, l.laid.protected());
        *form = printdlg::form(Some(&listing.dests), at, l.laid.pages());
        **prefs = prefs_on(&listing.dests, at);
        *prefs_at = at;
        *rows = Some(listing);
        *listed = Some(l);
        if *armed && let Some((poster, _)) = &self.msgs {
            let poster = poster.clone();
            self.print_ok(poster);
        }
        true
    }

    /// Draw `win`; the preview also asks its drawing thread for the page it now wants.
    pub fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        if self.errors.owns(win) {
            self.errors.draw(c, &forms, &ctx.text);
            return;
        }
        if win == PREVIEW {
            self.preview_scale = c.scale().max(1);
            let Some(lay) = self.preview_layout(ctx) else {
                return;
            };
            let Some(Open::Preview { preview, pages, .. }) = &mut self.open else {
                return;
            };
            if let Some(want) = preview.wanted(&lay) {
                pages.send(want).ok();
            }
            let p = Paint {
                s: 1,
                ..forms.paint()
            };
            c.fill_rect(c.bounds(), p.cs.button_face);
            printpreview::draw(c, &ctx.text, &p, preview, &lay, forms.fonts.size_px);
            return;
        }
        let Some(f) = self.dialog(win) else {
            return;
        };
        let p = Paint {
            s: 1,
            ..forms.paint()
        };
        c.fill_rect(c.bounds(), p.cs.button_face);
        let px = forms.fonts.size_px;
        match win {
            PAGE_SETUP => pagesetup::draw(c, &ctx.text, &p, f, px),
            _ => form::draw(c, &ctx.text, &p, f, true, px),
        }
    }

    pub fn access(&self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        if self.errors.owns(win) {
            self.errors.access(tree, &ctx.text, &forms);
            return;
        }
        let Some(f) = self.dialog(win) else {
            return;
        };
        let px = forms.fonts.size_px;
        match (win, &self.open) {
            (PAGE_SETUP, _) => {
                if let Some(n) = pagesetup::access(f, tree, ROOT, &ctx.text, px) {
                    tree.set_focus(n);
                }
            }
            (PREVIEW, Some(Open::Preview { preview, .. })) => {
                let Some(lay) = self.preview_layout(ctx) else {
                    return;
                };
                if let Some(n) = printpreview::access(preview, &lay, tree, ROOT, &ctx.text, px) {
                    tree.set_focus(n);
                }
            }
            _ => oneshot::access_form(f, tree, &ctx.text, px),
        }
    }

    /// The dialog form behind `win`, for its drop lists and a screen reader.
    pub fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        let form = self.dialog_mut(win)?;
        Some(DropForm { form, px: None })
    }
}

/// Posts the answer `work` gives, or `failed` with the panic's message should it panic, so the
/// answer [`Printing::idle`] waits for always comes.
fn answer(poster: &Poster<Msg>, failed: impl FnOnce(String) -> Msg, work: impl FnOnce() -> Msg) {
    let msg = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|p| {
        let why = (p.downcast_ref::<&str>().map(|s| s.to_string()))
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        log::warn!("print: a job's thread panicked: {why}");
        failed(why)
    });
    poster.post(msg);
}

/// A job or a Save as PDF on its thread; `unheld` while a quit does not wait for it, as nothing
/// is lost if it is dropped: cupsd sets up a driverless printer's queue, or the Save dialog is
/// open.
struct Job {
    handle: JoinHandle<()>,
    unheld: Arc<AtomicBool>,
}

impl Job {
    fn waited_for(&self) -> bool {
        !self.handle.is_finished() && !self.unheld.load(Ordering::Relaxed)
    }
}

/// A program quitting while a job is still being drawn or sent, or a PDF written, waits for it,
/// up to [`QUIT_WAIT`]: the app is dropped after its windows are gone. A job whose driverless
/// printer cupsd is still setting up has sent nothing yet and is dropped, not waited out; one
/// still being drawn is waited for through that setup too. A Save as PDF whose dialog is still
/// open is dropped, and the dialog closes with the program; one named while the quit waits for
/// another job is waited for as well, within the same [`QUIT_WAIT`].
impl Drop for Printing {
    fn drop(&mut self) {
        let until = Instant::now() + QUIT_WAIT;
        let mut waited: Vec<&Job> = Vec::new();
        loop {
            // Before the rest are looked at, so one that a finished job set going is seen.
            waited.retain(|j| !j.handle.is_finished());
            for j in self.sending.iter().filter(|j| j.waited_for()) {
                if !waited.iter().any(|w| std::ptr::eq(*w, j)) {
                    waited.push(j);
                }
            }
            if waited.is_empty() {
                break;
            }
            if Instant::now() >= until {
                log::warn!(
                    "print: quit with a job still being sent or a PDF being written; it was cut off"
                );
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if self.sending.iter().any(|j| !j.handle.is_finished()) {
            log::warn!(
                "print: quit while cupsd was setting up a printer or a Save dialog was open; \
                 that job was dropped"
            );
        }
    }
}

/// Draw each page of `laid` `wanted` asks for, at the size it asks, until the preview drops its
/// end; asks that pile up while a page is drawn are skipped for the last.
fn draw_pages(laid: &Laid, wanted: &Receiver<(u32, (u32, u32))>, out: impl Fn(u32, Canvas)) {
    let paper = laid.setup().size();
    while let Ok(mut want) = wanted.recv() {
        while let Ok(later) = wanted.try_recv() {
            want = later;
        }
        let (page, size) = want;
        laid.draw(Range::Pages(page + 1, page + 1), |_, c, at| {
            out(page, printpreview::sheet(c, at, paper, size));
        });
    }
}

/// `ev` given to the preview's buttons, redrawn also when the page's box `view` changed.
fn buttons(preview: &mut Preview, ev: &Event, ctx: &Ctx, view: bool) -> Action {
    match form_input(&mut preview.form, ev, ctx) {
        Some(form::Event::Pressed(id)) => preview.pressed(id),
        Some(form::Event::Cancel) => Action::Close,
        e => redraw(view || e.is_some_and(|e| e != form::Event::None)),
    }
}

fn redraw(changed: bool) -> Action {
    match changed {
        true => Action::Redraw,
        false => Action::None,
    }
}

/// The choices of `dests[at]` at its defaults.
fn prefs_on(dests: &[Dest], at: usize) -> Prefs {
    Prefs::new(dests.get(at).map(|d| d.options.clone()).unwrap_or_default())
}

/// What Print asks of the printer for one job.
struct JobAsks {
    /// The job's name in the print queue.
    title: String,
    copies: u32,
    asks: Vec<(Kind, String)>,
}

/// Draw `laid`'s pages in `range` one at a time into a PDF and send it to `queue`; for a
/// `driverless` printer, to the temporary queue cupsd makes for it once there is a page to send.
/// The job's id, none when no page was drawn and nothing was sent, and what printed blank or was
/// left out.
fn send(
    server: &http::Server,
    laid: &Laid,
    range: Range,
    queue: &str,
    driverless: Option<cups::Driverless>,
    job: JobAsks,
    unheld: &AtomicBool,
) -> Result<(Option<i32>, Missed), cups::Error> {
    let (pdf, missed) =
        spool::to_file(laid, range).map_err(|e| cups::Error::Spool(e.to_string()))?;
    if missed.nothing {
        return Ok((None, missed));
    }
    let user = login_name();
    let queue = match driverless {
        Some(printer) => {
            unheld.store(true, Ordering::Relaxed);
            let made = cups::create_local(server, &user, queue, &printer);
            unheld.store(false, Ordering::Relaxed);
            let made = made?;
            log::info!("print: temporary queue {made} for {}", printer.uri);
            made
        }
        None => queue.to_string(),
    };
    let job = cups::Job {
        title: job.title,
        pdf,
        copies: job.copies,
        media: laid.setup().paper().media.to_string(),
        asks: job.asks,
    };
    cups::print(server, &user, &queue, job).map(|id| (Some(id), missed))
}

/// The runs of blank pages, or the files left out, a box names before it counts the rest.
const LISTED_RUNS: usize = 8;

/// What the box after a job says of `missed`: the files it left out, else its blank pages.
fn missed_text(missed: &Missed) -> String {
    if missed.left_out.is_empty() {
        let (pages, more) = page_list(&missed.blank);
        return tr!(
            "print-pages-blank",
            count = missed.blank.len(),
            pages = pages,
            more = more
        );
    }
    let names = &missed.left_out;
    let files = names[..names.len().min(LISTED_RUNS)].join(", ");
    let more = names.len().saturating_sub(LISTED_RUNS);
    let count = names.len();
    match missed.nothing {
        true => tr!(
            "print-files-none",
            count = count,
            files = files,
            more = more
        ),
        false => tr!(
            "print-files-left-out",
            count = count,
            files = files,
            more = more
        ),
    }
}

/// Pages (from 0) as the Print dialog's Pages box takes them, from 1: runs of three or more as
/// ranges ("2, 5-7"), the first [`LISTED_RUNS`] of them, and how many pages are left out.
fn page_list(pages: &[u32]) -> (String, usize) {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &p in pages {
        match runs.last_mut() {
            Some((_, last)) if *last + 1 == p => *last = p,
            _ => runs.push((p, p)),
        }
    }
    let mut out = Vec::new();
    for &(a, b) in runs.iter().take(LISTED_RUNS) {
        match b - a {
            0 => out.push(format!("{}", a + 1)),
            1 => out.extend([format!("{}", a + 1), format!("{}", b + 1)]),
            _ => out.push(format!("{}-{}", a + 1, b + 1)),
        }
    }
    let more = (runs.iter().skip(LISTED_RUNS))
        .map(|(a, b)| (b - a) as usize + 1)
        .sum();
    (out.join(", "), more)
}

/// The account requests to cupsd go out under.
pub fn login_name() -> String {
    if let Ok(u) = std::env::var("USER")
        && !u.is_empty()
    {
        return u;
    }
    // SAFETY: getuid cannot fail and touches no memory of ours.
    let uid = unsafe { libc::getuid() };
    reprisefs::sysinfo::account(uid)
        .map(|(login, _)| login)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mods;
    use reprisekit::controls::printpreview::Zoom;

    fn ctx() -> Ctx {
        Ctx::new(
            Theme::default(),
            Rc::new(TextRenderer::load(&reprisekit::theme::FontConfig::default())),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            crate::Waker::noop(),
        )
        .with_size((640, 480))
    }

    #[test]
    fn a_job_with_pages_printed_blank_names_them_in_a_box() {
        let ctx = ctx();
        let mut p = Printing::new("Document Viewer");
        p.poster(&ctx).post(Msg::Sent(Ok(Missed::default())));
        assert!(!p.wake(), "a whole job says nothing");
        assert!(!p.errors.is_shown());
        p.poster(&ctx)
            .post(Msg::Sent(Ok(blank(vec![1, 4, 5, 6, 8, 9]))));
        assert!(p.wake());
        let shown = p.errors.shown().expect("a box over the blank pages");
        assert_eq!(
            shown.fields.text,
            "The document was sent to the printer, but pages 2, 5-7, 9, 10 could not be drawn and print blank."
        );
        p.errors.close();
        p.poster(&ctx).post(Msg::Sent(Ok(blank(vec![0]))));
        p.wake();
        let shown = p.errors.shown().expect("a box over the blank page");
        assert_eq!(
            shown.fields.text,
            "The document was sent to the printer, but page 1 could not be drawn and prints blank."
        );
        p.errors.close();
        let every_other: Vec<u32> = (0..1000).step_by(2).collect();
        p.poster(&ctx).post(Msg::Sent(Ok(blank(every_other))));
        p.wake();
        let shown = p.errors.shown().expect("a box over the blank pages");
        assert_eq!(
            shown.fields.text,
            "The document was sent to the printer, but pages 1, 3, 5, 7, 9, 11, 13, 15 and 492 more could not be drawn and print blank."
        );
    }

    fn blank(pages: Vec<u32>) -> Missed {
        Missed {
            blank: pages,
            ..Missed::default()
        }
    }

    #[test]
    fn a_job_that_left_files_out_names_them_in_a_box() {
        let ctx = ctx();
        let mut p = Printing::new("Explorer");
        let mut box_over = |names: &[&str], nothing| {
            let missed = Missed {
                blank: Vec::new(),
                left_out: names.iter().map(|n| n.to_string()).collect(),
                nothing,
            };
            p.poster(&ctx).post(Msg::Sent(Ok(missed)));
            assert!(p.wake());
            let text = p.errors.shown().expect("a box").fields.text.clone();
            p.errors.close();
            text
        };
        assert_eq!(
            box_over(&["fake.jpg"], false),
            "fake.jpg could not be printed and was left out of the document."
        );
        assert_eq!(
            box_over(&["a.jpg", "b.png"], true),
            "a.jpg, b.png could not be printed."
        );
        let many: Vec<String> = (1..=10).map(|i| format!("{i}.png")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(
            box_over(&many, false),
            "1.png, 2.png, 3.png, 4.png, 5.png, 6.png, 7.png, 8.png and 2 more could not be printed and were left out of the document."
        );
    }

    fn preview(p: &Printing) -> &Preview {
        match &p.open {
            Some(Open::Preview { preview, .. }) => preview,
            _ => panic!("Print Preview is open"),
        }
    }

    fn click(p: &mut Printing, id: &str, ctx: &mut Ctx) {
        click_in(p, PREVIEW, id, ctx);
    }

    /// Presses and releases on button `id` of window `win`; the release's step.
    fn click_in(p: &mut Printing, win: WinId, id: &str, ctx: &mut Ctx) -> Step {
        let r = p
            .dialog(win)
            .and_then(|f| f.item(id))
            .expect("the button")
            .rect;
        let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
        let (button, mods) = (crate::BTN_LEFT, Mods::default());
        let press = PointerInput::Press {
            x,
            y,
            button,
            time: 0,
            mods,
        };
        p.event(win, &Event::Pointer(press), ctx);
        let release = PointerInput::Release { x, y, button, mods };
        p.event(win, &Event::Pointer(release), ctx)
    }

    fn queues(names: &[&str], default: Option<&str>) -> cups::Queues {
        let mut q = cups::Queues::default();
        q.list = (names.iter())
            .map(|n| Dest {
                name: n.to_string(),
                ..Default::default()
            })
            .collect();
        q.default = default.map(Into::into);
        q
    }

    #[test]
    fn save_as_pdf_comes_first_and_picked_unless_a_printer_is_the_default() {
        let q = queues(&["Laser", "Office"], Some("Office"));
        let (rows, at) = Rows::of(&Ok(q), false);
        let pdf = Target::Pdf;
        assert_eq!(rows.targets, [Target::Queue(0), Target::Queue(1), pdf]);
        assert_eq!(at, 1, "the default printer is picked");
        let (rows, at) = Rows::of(&Ok(queues(&["Laser"], None)), false);
        assert_eq!((rows.targets, at), (vec![pdf, Target::Queue(0)], 0));
        assert_eq!(rows.dests[0].name, "Save as PDF");
        let (rows, at) = Rows::of(&Err(cups::Error::NotRunning), false);
        assert_eq!((rows.targets, at), (vec![pdf], 0), "with no print service");
    }

    /// The Comment row of the dialog opened on `queues`, with its first pick.
    fn comment(queues: Result<cups::Queues, cups::Error>) -> String {
        let (rows, at) = Rows::of(&queues, false);
        let f = printdlg::form(Some(&rows.dests), at, 1);
        match f.item(printdlg::COMMENT).map(|i| &i.control) {
            Some(form::Control::Label { text, .. }) => text.clone(),
            _ => panic!("a Comment row"),
        }
    }

    #[test]
    fn save_as_pdf_says_why_no_printer_is_listed_and_nothing_beside_printers() {
        assert_eq!(
            comment(Err(cups::Error::NotRunning)),
            "The printing service is not running"
        );
        assert_eq!(comment(Ok(queues(&[], None))), "No printers are installed");
        assert_eq!(
            comment(Err(cups::Error::Http(500))),
            "The printers could not be listed"
        );
        assert_eq!(comment(Ok(queues(&["Laser"], None))), "");
    }

    #[test]
    fn save_as_pdf_says_that_a_protected_documents_pdf_has_no_password() {
        let said = "The PDF will have no password";
        let gone = "The printing service is not running";
        for (queues, why) in [
            (Ok(queues(&["Laser"], None)), ""),
            (Err(cups::Error::NotRunning), gone),
        ] {
            let (rows, _) = Rows::of(&queues, true);
            let pdf = rows.targets.iter().position(|t| *t == Target::Pdf).unwrap();
            assert_eq!(rows.dests[pdf].info, said);
            assert_eq!(rows.dests[pdf].location, why, "why no printer is listed");
            let others = rows.dests.iter().filter(|d| d.info == said).count();
            assert_eq!(others, 1, "no printer says it");
        }
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let (rows, at) = Rows::of(&Ok(cups::Queues::default()), true);
            vec![("protected".into(), printdlg::form(Some(&rows.dests), at, 1))]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn enter_while_looking_for_printers_prints_once_they_are_listed() {
        let ctx = ctx();
        let mut p = Printing::new("Test");
        let font = TextFont {
            family: String::new(),
            bold: false,
            italic: false,
            pt: 10,
        };
        let doc = Doc::Text {
            font,
            lines: vec!["text".into()],
        };
        let laid = Arc::new(Laid::new(doc, p.setup.clone(), "t.txt"));
        p.print_laid("t.txt", &ctx, {
            let laid = laid.clone();
            move || laid
        });
        let enter = Event::Key(crate::KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: Mods::default(),
            edit: None,
        });
        let mut ctx = ctx;
        let Step::Reply(reply) = p.event(PRINT, &enter, &mut ctx) else {
            panic!("a reply");
        };
        assert_eq!(reply.handoffs, 1, "a token for a file dialog");
        assert_eq!(p.children().len(), 1, "the dialog waits for the printers");
        let ask = p.asks;
        let listed = Listed {
            queues: Ok(queues(&[], None)),
            laid,
        };
        assert!(p.listed(ask, Box::new(listed)));
        assert!(p.children().is_empty(), "Print went ahead");
        assert!(p.to_pdf.is_some(), "Save as PDF waits for its token");
    }

    #[test]
    fn print_on_a_listed_printer_asks_no_token() {
        let ctx = ctx();
        let mut p = Printing::new("Test");
        let doc = Doc::Text {
            font: TextFont {
                family: String::new(),
                bold: false,
                italic: false,
                pt: 10,
            },
            lines: vec!["text".into()],
        };
        let laid = Arc::new(Laid::new(doc, p.setup.clone(), "t.txt"));
        p.print_laid("t.txt", &ctx, {
            let laid = laid.clone();
            move || laid
        });
        let queue = "reprise-test-no-such-queue";
        let ask = p.asks;
        let listed = Listed {
            queues: Ok(queues(&[queue], Some(queue))),
            laid,
        };
        assert!(p.listed(ask, Box::new(listed)));
        let enter = Event::Key(crate::KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: Mods::default(),
            edit: None,
        });
        let mut ctx = ctx;
        let Step::Reply(reply) = p.event(PRINT, &enter, &mut ctx) else {
            panic!("a reply");
        };
        assert_eq!(reply.handoffs, 0, "no file dialog to hand a token to");
        assert!(p.children().is_empty(), "Print went ahead");
        assert!(p.to_pdf.is_none(), "the job went to the printer");
        assert!(!p.idle(), "the job's answer is still to come");
        let end = Instant::now() + Duration::from_secs(10);
        while !p.errors.is_shown() {
            assert!(Instant::now() < end, "the refusal comes back");
            p.wake();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!p.idle(), "the box is up");
        p.errors.close();
        assert!(p.idle());
    }

    #[test]
    fn a_job_whose_thread_panics_still_answers_and_print_turns_idle() {
        let ctx = ctx();
        let mut p = Printing::new("Test");
        let poster = p.poster(&ctx);
        p.awaiting = 1;
        std::thread::spawn(move || {
            let failed = |why| Msg::PdfFailed(topdf::Failure::Write(why));
            answer(&poster, failed, || panic!("a picture the drawer chokes on"));
        })
        .join()
        .expect("the panic stays on the job's thread");
        assert!(p.wake(), "the failure is shown");
        assert!(!p.idle(), "the box is up");
        p.errors.close();
        assert!(p.idle());
    }

    #[test]
    fn a_job_with_nothing_to_print_asks_for_no_driverless_queue() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fake.jpg");
        std::fs::write(&fake, b"not a picture").unwrap();
        let laid = Laid::new(Doc::Files(vec![fake]), locale_setup(), "fake.jpg");
        let no_cupsd = http::Server::Tcp("127.0.0.1:1".into());
        let printer = cups::Driverless {
            uri: "dnssd://Printer._ipp._tcp.local/".into(),
            info: "Printer".into(),
        };
        let job = JobAsks {
            title: "fake.jpg".into(),
            copies: 1,
            asks: Vec::new(),
        };
        let unheld = AtomicBool::new(false);
        let sent = send(
            &no_cupsd,
            &laid,
            Range::All,
            "Printer",
            Some(printer),
            job,
            &unheld,
        );
        let (id, missed) = sent.expect("cupsd is never asked");
        assert_eq!(id, None);
        assert!(missed.nothing);
    }

    #[test]
    fn a_quit_while_a_job_is_drawn_waits_for_it_through_its_queue_setup() {
        let mut p = Printing::new("Test");
        let unheld = Arc::new(AtomicBool::new(false));
        let sent = Arc::new(AtomicBool::new(false));
        let (flag, done) = (unheld.clone(), sent.clone());
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            flag.store(true, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(50));
            flag.store(false, Ordering::Relaxed);
            done.store(true, Ordering::Relaxed);
        });
        p.sending.push(Job { handle, unheld });
        drop(p);
        assert!(
            sent.load(Ordering::Relaxed),
            "the job was sent before the quit"
        );
    }

    /// One page that takes a while to draw, and what tells when its drawing starts.
    fn slow_page() -> (ToPdf, Receiver<()>) {
        let (tx, started) = std::sync::mpsc::channel();
        let draw = move |_, (w, h)| {
            let _ = tx.send(());
            std::thread::sleep(Duration::from_millis(200));
            Some(Canvas::new(w, h))
        };
        let doc = Doc::Pages {
            sizes: vec![(72.0, 72.0)],
            draw: Arc::new(draw),
            copy: None,
            protected: false,
        };
        let pdf = ToPdf {
            laid: Arc::new(Laid::new(doc, locale_setup(), "a.pdf")),
            range: Range::All,
        };
        (pdf, started)
    }

    #[test]
    fn a_quit_while_a_pdf_is_written_waits_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        let mut p = Printing::new("Test");
        let poster = p.poster(&ctx());
        let (pdf, started) = slow_page();
        let picked = path.clone();
        p.write_pdf(poster, pdf, move || Ok(Some(picked)), |_| {});
        started.recv().expect("the page is drawn");
        drop(p);
        let written = std::fs::read(&path).expect("the PDF is there after the quit");
        assert!(written.ends_with(b"%%EOF\n"), "written whole");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "nothing left beside it"
        );
    }

    #[test]
    fn a_pdf_named_while_a_quit_waits_for_a_job_is_waited_for_too() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        let mut p = Printing::new("Test");
        let poster = p.poster(&ctx());
        let (pdf, started) = slow_page();
        let picked = path.clone();
        let ask = move || {
            std::thread::sleep(Duration::from_millis(200));
            Ok(Some(picked))
        };
        p.write_pdf(poster, pdf, ask, |_| {});
        let handle = std::thread::spawn(move || started.recv().expect("the page is drawn"));
        let unheld = Arc::new(AtomicBool::new(false));
        p.sending.push(Job { handle, unheld });
        drop(p);
        let written = std::fs::read(&path).expect("the PDF is there after the quit");
        assert!(written.ends_with(b"%%EOF\n"), "written whole");
    }

    #[test]
    fn a_quit_with_the_save_dialog_open_waits_for_nobody() {
        let mut p = Printing::new("Test");
        let poster = p.poster(&ctx());
        let (pdf, started) = slow_page();
        let (answer, dialog) = std::sync::mpsc::channel::<()>();
        let ask = move || {
            let _ = dialog.recv();
            Ok(None)
        };
        p.write_pdf(poster, pdf, ask, |_| {});
        let quit = Instant::now();
        drop(p);
        assert!(quit.elapsed() < Duration::from_secs(10), "it did not wait");
        drop(answer);
        assert!(started.recv().is_err(), "no page was drawn");
    }

    /// The form the listing replaces offers no choice to carry over: Copies and Pages are greyed
    /// until the printers are listed.
    #[test]
    fn while_looking_for_printers_copies_and_range_stay_as_they_opened() {
        let mut ctx = ctx();
        let mut p = Printing::new("Test");
        p.print_laid("t.txt", &ctx, || {
            let doc = Doc::Text {
                font: TextFont {
                    family: String::new(),
                    bold: false,
                    italic: false,
                    pt: 10,
                },
                lines: vec!["text".into()],
            };
            Arc::new(Laid::new(doc, locale_setup(), "t.txt"))
        });
        let key = |sym| {
            Event::Key(crate::KeyInput {
                sym,
                utf8: None,
                mods: Mods::default(),
                edit: None,
            })
        };
        use reprisekit::textedit::keysym::{TAB, UP};
        for sym in [TAB, UP, UP, TAB, UP, TAB, UP, TAB, UP] {
            p.event(PRINT, &key(sym), &mut ctx);
        }
        let Some(Open::Print { form, .. }) = &p.open else {
            panic!("the dialog is open");
        };
        let choice = printdlg::read(form, 1).expect("a choice");
        assert_eq!((choice.copies, choice.range), (1, Range::All));
    }

    fn prefs(p: &Printing) -> &Prefs {
        match &p.open {
            Some(Open::Print { prefs, .. }) => prefs,
            _ => panic!("Print is open"),
        }
    }

    #[test]
    fn preferences_last_until_another_printer_is_picked_and_cancel_drops_them() {
        use reprisekit::controls::printprefs::{Options, SIDES, Setting};
        let mut ctx = ctx();
        let mut p = Printing::new("Test");
        let doc = Doc::Text {
            font: TextFont {
                family: String::new(),
                bold: false,
                italic: false,
                pt: 10,
            },
            lines: vec!["text".into()],
        };
        let laid = Arc::new(Laid::new(doc, p.setup.clone(), "t.txt"));
        p.print_laid("t.txt", &ctx, {
            let laid = laid.clone();
            move || laid
        });
        let mut q = queues(&["Laser", "Office"], Some("Laser"));
        q.list[0].options = Options {
            sides: Setting {
                choices: vec!["one-sided".into(), "two-sided-long-edge".into()],
                default: Some("one-sided".into()),
            },
            ..Default::default()
        };
        let ask = p.asks;
        p.listed(
            ask,
            Box::new(Listed {
                queues: Ok(q),
                laid,
            }),
        );
        let two_sided = vec![(Kind::Sides, "two-sided-long-edge".to_string())];

        click_in(&mut p, PRINT, printdlg::PREFS, &mut ctx);
        assert_eq!(p.children()[1].id, PREFS);
        assert_eq!(p.parent(PREFS), Some(PRINT));
        p.dialog_mut(PREFS).expect("the sheet").set_combo(SIDES, 1);
        click_in(&mut p, PREFS, printprefs::OK, &mut ctx);
        assert_eq!(p.children().len(), 1, "OK closes the sheet alone");
        assert_eq!(prefs(&p).changes(), two_sided);

        click_in(&mut p, PRINT, printdlg::PREFS, &mut ctx);
        let sheet = p.dialog_mut(PREFS).expect("the sheet");
        assert_eq!(
            sheet.combo_selected(SIDES),
            Some(1),
            "it reopens on the pick"
        );
        sheet.set_combo(SIDES, 0);
        click_in(&mut p, PREFS, printprefs::CANCEL, &mut ctx);
        assert_eq!(prefs(&p).changes(), two_sided, "Cancel keeps the last OK");

        let key = |sym| {
            Event::Key(crate::KeyInput {
                sym,
                utf8: None,
                mods: Mods::default(),
                edit: None,
            })
        };
        use reprisekit::textedit::keysym::{DOWN, UP};
        p.dialog_mut(PRINT)
            .expect("Print")
            .focus_id(printdlg::PRINTER);
        p.event(PRINT, &key(DOWN), &mut ctx);
        assert!(!prefs(&p).offered(), "Office reports no choice");
        p.event(PRINT, &key(UP), &mut ctx);
        assert!(prefs(&p).offered());
        assert_eq!(prefs(&p).changes(), [], "back on Laser at its defaults");
    }

    #[test]
    fn printers_closes_the_print_dialog_and_starts_the_printers_folder() {
        let mut ctx = ctx();
        let mut p = Printing::new("Test");
        p.open = Some(Open::Print {
            form: printdlg::form(None, 0, 1),
            ask: 0,
            listed: None,
            rows: None,
            armed: false,
            prefs: Box::default(),
            prefs_at: 0,
            sheet: None,
        });
        let Step::Reply(reply) = click_in(&mut p, PRINT, printdlg::PRINTERS, &mut ctx) else {
            panic!("a reply");
        };
        assert_eq!(
            reply.spawn,
            [vec![std::ffi::OsString::from("reprise-printers")]]
        );
        assert!(p.children().is_empty(), "the Print dialog closed");
    }

    #[test]
    fn a_click_on_a_preview_button_does_what_the_button_says() {
        let mut ctx = ctx();
        let mut p = Printing::new("Test");
        let font = TextFont {
            family: String::new(),
            bold: false,
            italic: false,
            pt: 10,
        };
        let doc = Doc::Text {
            font,
            lines: vec!["text".into()],
        };
        p.preview(doc, "t.txt", &ctx);
        let until = Instant::now() + Duration::from_secs(30);
        while preview(&p).pages == 0 {
            assert!(Instant::now() < until, "the document is laid out");
            p.wake();
            std::thread::sleep(Duration::from_millis(5));
        }
        click(&mut p, printpreview::ZOOM_IN, &mut ctx);
        assert_eq!(preview(&p).zoom, Zoom::Actual, "Zoom In zooms in");
        click(&mut p, printpreview::CLOSE, &mut ctx);
        assert!(p.children().is_empty(), "Close closes the preview");
    }
}
