//! reprise-printers: the CUPS Printers folder, queues, Properties, Add Printer Wizard, balloons and
//! tray icon; `--tray` starts with the folder hidden. Everything here is glue between the worker
//! thread and the window modules.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("printers");

mod addwiz;
mod avahi;
mod cups;
mod drop;
mod folder;
use repriseapp::print::{http, ipp};
mod lpwatch;
mod notifier;
mod pdfout;
mod pkexec;
mod pkhelper;
mod ppd;
mod props;
mod queue;
mod tray;
mod wins;
mod worker;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::Receiver;

use repriseapp::asks::{Answer, Asks};
use repriseapp::filedlg::{Driven, Host};
use repriseapp::formscroll;
use repriseapp::keys::{form_clipboard, form_input, sheet_input};
use repriseapp::oneshot::{self, MsgBox, NoticeBox};
use repriseapp::{
    App, BTN_LEFT, Child, Ctx, DropForm, Event, FileDrop, MAIN, PointerInput, Reply, WinId,
};
use reprisekit::access::Tree;
use reprisekit::controls::filedlg::{DlgMode, Fields as FileFields, FileDlg};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::msgbox::Fields;
use reprisekit::controls::{form, listview, propsheet, wizard};
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::{kit_tr, tr};

use cups::{JobState, PrinterState, Snapshot};
use wins::{Ids, Opened, Wins};
use worker::{Cmd, Msg};

const WIZARD: WinId = WinId::named("wizard");
const BROWSE: WinId = WinId::named("browse");

const PRINTER_ICON: &str = "printer";

fn printer_icon(theme: &Theme) -> &'static str {
    match theme.glass() {
        Some(_) => reprisekit::icontheme::GLASS_PRINTER_ICON,
        None => PRINTER_ICON,
    }
}

/// What a confirm box asks before it is sent.
enum Ask {
    Delete(String),
    Rename { old: String, new: String },
}

impl Ask {
    fn printer(&self) -> &str {
        match self {
            Ask::Delete(p) | Ask::Rename { old: p, .. } => p,
        }
    }
}

#[derive(Clone)]
enum Balloon {
    /// A click opens this printer's queue.
    Queue(String),
    /// A click opens the PDF a cups-pdf queue wrote, else the printer's queue; its buttons open
    /// the PDF or its folder.
    Pdf {
        printer: String,
        written: pdfout::Written,
    },
}

fn pdf_body(name: &str, printer: &str, w: &pdfout::Written) -> String {
    match &w.file {
        Some(file) => tr!(
            "balloon-printed-pdf",
            name = name,
            printer = printer,
            path = file.path.display().to_string()
        ),
        None => tr!(
            "balloon-printed-pdf-folder",
            name = name,
            printer = printer,
            folder = w.folder.display().to_string()
        ),
    }
}

fn button_label(b: pdfout::Button) -> String {
    match b {
        pdfout::Button::Open => tr!("balloon-open"),
        pdfout::Button::OpenFolder => tr!("balloon-show-in-folder"),
    }
}

#[derive(Default)]
struct PrintersApp {
    tray: Option<reprisetray::TrayHandle>,
    msgs: Option<Receiver<reprisetray::Msg>>,
    rx: Option<Receiver<Msg>>,
    worker: Option<worker::Handle>,
    snapshot: Snapshot,
    user: String,
    tray_state: Option<reprisetray::Shown>,
    folder: folder::Folder,
    queues: Wins<queue::Queue>,
    props: Wins<props::PropsSheet>,
    /// A sheet opened from a queue window, with that window: it covers it and closes with it.
    /// Any other sheet is the folder's.
    sheet_over: HashMap<WinId, WinId>,
    ids: Ids,
    wizard: Option<addwiz::AddWizard>,
    /// How many were opened: the newest one's [`addwiz::AddWizard::id`].
    wizards: u64,
    browse: Option<(Host, FileDlg)>,
    confirm: Asks<Ask>,
    note: NoticeBox,
    warn_icon: Option<Canvas>,
    info_icon: Option<Canvas>,
    question_icon: Option<Canvas>,
    /// The folder's rows' icon, at [`listview::icon_px`] for the text size.
    row_icon: Option<Canvas>,
    icon32: Option<Canvas>,
    doc_icon: Option<Canvas>,
    /// The rows' icon edge, the scale and the printer's icon name the icons were fetched at; 0
    /// before the first fetch.
    icons_at: (i32, i32, &'static str),
    refit: bool,
    refit_queues: HashSet<WinId>,
    /// The folder's least width under the shell layout, at the last draw.
    shell_min_w: Option<i32>,
    hidden: bool,
    tray_only: bool,
    watching: bool,
    /// What each balloon sent opens, by its tag.
    balloons: Vec<Balloon>,
    announced: HashSet<String>,
    select: Option<String>,
    /// Printers cupsd renamed whose new name a snapshot has yet to show: their windows stay.
    renaming: HashSet<String>,
    /// A renamed printer whose Ports tab opens once cupsd has it, to type its password again.
    ports_after: Option<String>,
    text: Option<Rc<TextRenderer>>,
    /// `Ctx::forms` at the last event, for `children` and `initial_size`, which have no `Ctx`.
    forms: Theme,
    /// The drag over the main window carries files and no box covers it.
    drag_files: bool,
    /// Drops waiting for their data, by what each landed on.
    landed: HashMap<repriseapp::DropId, drop::Landed>,
    waker: Option<repriseapp::Waker>,
    /// The scanners SANE finds, while `scanimage` looks for them.
    scanners: Option<Receiver<Result<Vec<repriseapp::scan::Device>, repriseapp::scan::Error>>>,
    admin_prompts: cups::Prompts,
    /// The folder looked for scanners since it last showed; Refresh looks again.
    scanners_asked: bool,
}

impl PrintersApp {
    fn new(tray_only: bool) -> PrintersApp {
        PrintersApp {
            hidden: tray_only,
            tray_only,
            user: cups::Client::new().user,
            forms: repriseapp::start_forms(),
            ..PrintersApp::default()
        }
    }

    fn fonts(&mut self) {
        self.text = Some(repriseapp::start_text());
    }

    fn send(&self, cmd: Cmd) {
        if let Some(w) = &self.worker {
            w.send(cmd);
        }
    }

    fn push_tray(&mut self) {
        let next = tray::shown(&self.snapshot, &self.user);
        if self.tray_state.as_ref() == Some(&next) {
            return;
        }
        if let Some(t) = &self.tray {
            t.set_state(next.clone());
        }
        self.tray_state = Some(next);
    }

    fn sync_watching(&mut self) {
        let on = !self.hidden
            || !self.queues.is_empty()
            || !self.props.is_empty()
            || self.wizard.is_some();
        if on != self.watching {
            self.watching = on;
            self.send(Cmd::Watching(on));
        }
    }

    fn balloon(&mut self, summary: &str, body: &str, printer: &str) {
        let Some(t) = &self.tray else {
            return;
        };
        let tag = self.balloons.len() as u32;
        self.balloons.push(Balloon::Queue(printer.to_string()));
        t.notify_clickable(summary, body, tag);
    }

    fn pdf_balloon(&mut self, name: &str, printer: &str, written: pdfout::Written) {
        let Some(t) = &self.tray else {
            return;
        };
        let body = pdf_body(name, printer, &written);
        let labels: Vec<String> = written.buttons().iter().map(|b| button_label(*b)).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let tag = self.balloons.len() as u32;
        self.balloons.push(Balloon::Pdf {
            printer: printer.to_string(),
            written,
        });
        t.notify_buttons(&tr!("balloon-printed-title"), &body, tag, &labels);
    }

    fn pdf_button(&mut self, tag: u32, i: usize) {
        let Some(Balloon::Pdf { written, .. }) = self.balloons.get(tag as usize) else {
            return;
        };
        if let Some(&button) = written.buttons().get(i) {
            self.open_written(written.clone(), button);
        }
    }

    /// On a thread, as the folder may sit on a mount that stops answering.
    fn open_written(&self, written: pdfout::Written, button: pdfout::Button) {
        let handoff = (self.tray.as_ref())
            .and_then(|t| t.take_handoff())
            .unwrap_or_default();
        // SAFETY: getuid has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        std::thread::spawn(move || {
            repriseapp::spawn_opening(&written.opening(button, uid), &handoff);
        });
    }

    /// A notice about `printer` covers its Properties sheet, else its queue, else the folder.
    fn notify(&mut self, printer: Option<&str>, title: &str, body: String) {
        let icon = self.warn_icon.clone();
        let over = self.notice_over(printer);
        self.note.show_over(over, title, body, icon);
    }

    /// [`Self::notify`] for word that something went right: the information icon, no sound.
    fn inform(&mut self, printer: &str, title: &str, body: String) {
        let icon = self.info_icon.clone();
        let over = self.notice_over(Some(printer));
        self.note.inform_over(over, title, body, icon);
    }

    fn notice_over(&self, printer: Option<&str>) -> WinId {
        let over = printer.and_then(|p| self.props.of(p).or_else(|| self.queues.of(p)));
        over.unwrap_or(MAIN)
    }

    fn withdraw_orphans(&mut self) {
        let (queues, props) = (&self.queues, &self.props);
        let mut orphans = Vec::new();
        self.sheet_over
            .retain(|&sheet, queue| match queues.get(*queue) {
                None => {
                    orphans.push(sheet);
                    false
                }
                Some(_) => props.get(sheet).is_some(),
            });
        for &sheet in &orphans {
            self.props.close(sheet);
        }
        if !orphans.is_empty() {
            self.sync_watching();
        }
        let (queues, props) = (&self.queues, &self.props);
        self.note
            .withdraw(|w| w != MAIN && queues.get(w).is_none() && props.get(w).is_none());
    }

    fn snapshot_in(&mut self, s: Snapshot) {
        let mut problems = Vec::new();
        for p in &s.printers {
            let broken = p.state == PrinterState::Stopped && !p.paused();
            let mine = s.jobs_of(&p.name).any(|j| j.owner == self.user);
            if broken && mine && self.announced.insert(p.name.clone()) {
                let body = if p.message.is_empty() {
                    tr!(
                        "balloon-problem",
                        name = p.name.as_str(),
                        status = p.status_word()
                    )
                } else {
                    tr!(
                        "balloon-problem-message",
                        name = p.name.as_str(),
                        message = p.message.as_str()
                    )
                };
                problems.push((body, p.name.clone()));
            }
            if !broken {
                self.announced.remove(&p.name);
            }
        }
        self.announced
            .retain(|n| s.printers.iter().any(|p| &p.name == n));
        self.snapshot = s;
        let snap = &self.snapshot;
        self.renaming.retain(|n| snap.printer(n).is_none());
        if snap.running {
            self.confirm
                .withdraw(|ask| snap.printer(ask.printer()).is_none());
        }
        self.folder.refresh(&self.snapshot, self.row_icon.as_ref());
        self.refit = true;
        let (snap, renaming) = (&self.snapshot, &self.renaming);
        self.queues.retain(|q| {
            let keep = snap.printer(&q.printer).is_some()
                || !snap.running
                || renaming.contains(&q.printer);
            if keep {
                q.refresh(snap);
            }
            keep
        });
        let queues = &self.queues;
        self.refit_queues.retain(|id| queues.get(*id).is_some());
        self.props.retain(|p| match snap.printer(&p.printer) {
            Some(pr) => {
                p.refresh(pr, false);
                true
            }
            None => !snap.running || renaming.contains(&p.printer),
        });
        self.withdraw_orphans();
        // After the tray shows the problem, so its balloons wear that picture.
        self.push_tray();
        for (body, name) in problems {
            self.balloon(&tr!("balloon-problem-title"), &body, &name);
        }
    }

    fn job_ended(&mut self, j: cups::Job, written: Option<pdfout::Written>) {
        if j.owner != self.user {
            return;
        }
        let name = if j.name.is_empty() {
            tr!("queue-untitled")
        } else {
            j.name.clone()
        };
        match j.state {
            JobState::Completed if let Some(w) = written => self.pdf_balloon(&name, &j.printer, w),
            JobState::Completed => self.balloon(
                &tr!("balloon-printed-title"),
                &tr!("balloon-printed", name = name, printer = j.printer.as_str()),
                &j.printer,
            ),
            JobState::Aborted => self.balloon(
                &tr!("balloon-not-printed-title"),
                &tr!(
                    "balloon-not-printed",
                    name = name,
                    printer = j.printer.as_str()
                ),
                &j.printer,
            ),
            _ => {}
        }
    }

    fn scanners_due(&self) -> bool {
        !self.hidden && !self.scanners_asked
    }

    /// Off the loop, unless a look is out already.
    fn list_scanners(&mut self) {
        self.scanners_asked = true;
        if self.scanners.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let _ = tx.send(repriseapp::scan::list());
            if let Some(w) = waker {
                w.wake();
            }
        });
        self.scanners = Some(rx);
    }

    /// True when the scanners landed; none without `scanimage` or when it fails.
    fn scanners_in(&mut self) -> bool {
        let Some(found) = self.scanners.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return false;
        };
        self.scanners = None;
        let found = found.unwrap_or_else(|e| {
            log::info!("scanners: {e:?}");
            Vec::new()
        });
        self.folder.set_scanners(found, &self.snapshot);
        self.refit = true;
        true
    }

    fn wake(&mut self) -> Reply {
        let listed = self.scanners_in();
        let reply = self.woke();
        if self.scanners_due() && self.waker.is_some() {
            self.list_scanners();
        }
        match listed {
            true => reply.and(Reply::redraw_all()),
            false => reply,
        }
    }

    fn woke(&mut self) -> Reply {
        let mut latest = None;
        let mut ended = Vec::new();
        let mut drop_box = None;
        while let Some(m) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match m {
                Msg::Snapshot(s) => latest = Some(s),
                Msg::JobEnded(j, written) => ended.push((j, written)),
                Msg::Failed {
                    title,
                    body,
                    printer,
                } => self.notify(printer.as_deref(), &title, body),
                Msg::Renamed { old, new, made } => self.renamed(old, new, made),
                Msg::Modified {
                    printer,
                    change,
                    ok,
                } => {
                    if let Some(p) = self.props.by_printer_mut(&printer) {
                        p.modified(&change, ok);
                    }
                }
                Msg::Options(name, r) => {
                    let printer = self.snapshot.printer(&name).cloned();
                    if let (Some(p), Some(pr)) = (self.props.by_printer_mut(&name), printer) {
                        match r {
                            Ok(o) => p.set_options(o, &pr),
                            Err(e) => p.options_failed(&e.text()),
                        }
                    }
                }
                Msg::AskDelete(p) => self.ask_delete(p),
                Msg::AdminPrompts(on) => self.shield(on),
                Msg::Devices(r) => {
                    let out = self.wizard.as_mut().map(|w| w.devices_in(r));
                    self.search(out);
                }
                Msg::Network(r) => {
                    let out = self.wizard.as_mut().map(|w| w.network_in(r));
                    self.search(out);
                }
                Msg::Ppds(r) => {
                    if let Some(w) = &mut self.wizard {
                        w.ppds_in(r, &self.snapshot);
                    }
                }
                Msg::Added {
                    wizard,
                    name,
                    result,
                } => self.added(wizard, name, result),
                Msg::TestPage(p) => {
                    let body = tr!("balloon-test-page", printer = p.as_str());
                    self.inform(&p, &tr!("balloon-test-page-title"), body);
                }
                Msg::DropRefused { title, body } => {
                    let (over, icon) = (self.notice_over(None), self.warn_icon.clone());
                    self.note.list_over(over, &title, body, icon);
                    drop_box = self.note.win();
                }
            }
        }
        if let Some(s) = latest {
            self.snapshot_in(s);
        }
        for (j, written) in ended {
            self.job_ended(j, written);
        }
        let mut shown = None;
        let mut raised = false;
        let ports = self
            .ports_after
            .take_if(|n| self.snapshot.printer(n).is_some())
            .and_then(|n| self.open_props(&n, props::PORTS))
            .and_then(Opened::raise);
        while let Some(raw) = self.msgs.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let Some(msg) = tray::translate(raw, &self.snapshot, &self.user) else {
                continue;
            };
            raised = true;
            match msg {
                tray::TrayMsg::Folder => {
                    self.hidden = false;
                    shown = Some(repriseapp::MAIN);
                }
                tray::TrayMsg::Open => {
                    match tray::busy_printers(&self.snapshot, &self.user)
                        .first()
                        .cloned()
                    {
                        Some(p) => shown = Some(self.open_queue(&p).id()),
                        None => {
                            self.hidden = false;
                            shown = Some(repriseapp::MAIN);
                        }
                    }
                }
                tray::TrayMsg::Queue(i) => {
                    if let Some(p) = tray::busy_printers(&self.snapshot, &self.user)
                        .get(i)
                        .cloned()
                    {
                        shown = Some(self.open_queue(&p).id());
                    }
                }
                tray::TrayMsg::Balloon(tag) => match self.balloons.get(tag as usize).cloned() {
                    Some(Balloon::Pdf { written, .. }) if written.file.is_some() => {
                        self.open_written(written, pdfout::Button::Open);
                    }
                    Some(Balloon::Queue(p) | Balloon::Pdf { printer: p, .. }) => {
                        shown = Some(self.open_queue(&p).id());
                    }
                    None => {}
                },
                tray::TrayMsg::BalloonButton(tag, i) => self.pdf_button(tag, i),
            }
        }
        self.sync_watching();
        Reply {
            activate: reprisetray::handoff_for(self.tray.as_ref(), raised, shown),
            raise: drop_box.or(ports),
            ..Reply::redraw_all()
        }
    }

    fn open_queue(&mut self, printer: &str) -> Opened {
        let (icon, snap, prompts) = (&self.doc_icon, &self.snapshot, self.admin_prompts);
        let opened = self.queues.open(printer, &mut self.ids, || {
            let mut q = queue::Queue::new(printer);
            q.icon = icon.clone().map(Rc::new);
            q.refresh(snap);
            q.shield(prompts, snap);
            q
        });
        if let Opened::New(id) = opened {
            self.refit_queues.insert(id);
            self.send(Cmd::Refresh);
        }
        opened
    }

    fn open_props(&mut self, printer: &str, tab: usize) -> Option<Opened> {
        if let Some(p) = self.props.by_printer_mut(printer) {
            p.open_tab(tab);
            return self.props.of(printer).map(Opened::Already);
        }
        let pr = self.snapshot.printer(printer)?;
        let (icon, shield) = (&self.icon32, self.admin_prompts.any);
        let opened = self.props.open(printer, &mut self.ids, || {
            let mut p = props::PropsSheet::new(pr, icon.clone());
            p.shield_apply(shield);
            p.open_tab(tab);
            p
        });
        if let Opened::New(_) = opened {
            self.send(Cmd::Options(printer.into()));
        }
        Some(opened)
    }

    fn open_wizard(&mut self) {
        if self.wizard.is_none() {
            let mut w = addwiz::AddWizard::new(&self.snapshot, self.icon32.clone());
            self.wizards += 1;
            w.id = self.wizards;
            w.shield_admin(self.admin_prompts.any);
            self.wizard = Some(w);
            self.send(Cmd::Network(true));
            self.send(Cmd::Devices { prompt: false });
        }
    }

    fn close_wizard(&mut self) {
        self.wizard = None;
        self.browse = None;
        self.send(Cmd::Network(false));
    }

    /// The `wizard` that sent the add may be closed, and another one open.
    fn added(&mut self, wizard: u64, name: String, result: cups::Result<()>) {
        let sender = self.wizard.as_mut().filter(|w| w.id == wizard);
        match (result, sender) {
            (Ok(()), sender) => {
                if sender.is_some() {
                    self.close_wizard();
                }
                self.hidden = false;
                self.select = Some(name);
            }
            (Err(e), Some(w)) => w.add_failed(&e.text(), &self.snapshot),
            (Err(cups::Error::Dismissed), None) => {}
            (Err(e), None) => self.notify(None, &tr!("fail-add"), e.text()),
        }
    }

    fn search(&self, out: Option<addwiz::Outcome>) {
        if let Some(addwiz::Outcome::Search { prompt }) = out {
            self.send(Cmd::Devices { prompt });
        }
    }

    /// `device_uri` was typed in the same Apply. Without one, an address that may hold a password
    /// is asked about first, over window `from`: the new queue cannot copy it.
    fn start_rename(
        &mut self,
        old: String,
        new: String,
        device_uri: Option<String>,
        from: WinId,
        ctx: &mut Ctx,
    ) {
        let hidden = self
            .snapshot
            .printer(&old)
            .is_some_and(|p| cups::may_hide_password(&p.device_uri));
        if device_uri.is_some() || !hidden {
            return self.rename(old, new, device_uri);
        }
        let b = MsgBox::new(
            tr!("rename-title"),
            Fields {
                text: tr!("rename-text", old = old.as_str(), new = new.as_str()),
                icon: Some(ctx.box_icon(repriseapp::QUESTION_ICON)),
                buttons: vec![kit_tr!("yes"), kit_tr!("no")],
                default: 0,
                max_w: repriseapp::dialog_max_w(),
                shield: [self.admin_prompts.any, false, false],
                ..Default::default()
            },
        );
        self.confirm.ask_over(from, b, Ask::Rename { old, new });
    }

    fn rename(&self, old: String, new: String, device_uri: Option<String>) {
        self.send(Cmd::Rename {
            old,
            new,
            device_uri: device_uri.map(cups::DeviceUri),
        });
    }

    /// The windows of `old` take the name `new` once cupsd `made` it; else a sheet's name field
    /// goes back to `old`.
    fn renamed(&mut self, old: String, new: String, made: bool) {
        if !made {
            if self.ports_after.as_ref() == Some(&new) {
                self.ports_after = None;
            }
            if let Some(p) = self.props.by_printer_mut(&old) {
                p.rename_failed(&new);
            }
            return;
        }
        self.queues.rename(&old, &new);
        self.props.rename(&old, &new);
        if self.folder.selected_name() == Some(old.as_str()) {
            self.select = Some(new.clone());
        }
        self.renaming.insert(new);
    }

    /// Puts the administrator shield wherever `on` says a change asks, an open question's Yes
    /// included.
    fn shield(&mut self, on: cups::Prompts) {
        self.admin_prompts = on;
        self.folder.shield(on, &self.snapshot);
        if let Some(w) = &mut self.wizard {
            w.shield_admin(on.any);
        }
        for p in self.props.values_mut() {
            p.shield_apply(on.any);
        }
        for q in self.queues.values_mut() {
            q.shield(on, &self.snapshot);
        }
        for (b, _) in self.confirm.iter_mut() {
            b.fields.shield = [on.any, false, false];
        }
    }

    fn ask_delete(&mut self, printer: String) {
        if (self.confirm.iter()).any(|(_, k)| matches!(k, Ask::Delete(p) if *p == printer)) {
            return;
        }
        let b = MsgBox::new(
            tr!("delete-title"),
            Fields {
                text: tr!("delete-text", printer = printer.as_str()),
                icon: self.question_icon.clone(),
                buttons: vec![kit_tr!("yes"), kit_tr!("no")],
                default: 0,
                max_w: repriseapp::dialog_max_w(),
                shield: [self.admin_prompts.any, false, false],
                ..Default::default()
            },
        );
        self.confirm.ask(b, Ask::Delete(printer));
    }

    fn quit(&mut self) -> Reply {
        Reply {
            quit: true,
            ..Reply::none()
        }
    }

    fn close_main(&mut self) -> Reply {
        if self.tray.is_none() {
            return self.quit();
        }
        self.hidden = true;
        self.scanners_asked = false;
        self.sync_watching();
        Reply::redraw()
    }

    /// Fetches the icons on the first event with a [`Ctx`], which `Event::Wake` does not carry,
    /// and before each draw: the crumbs' and the rows' follow the text size, all of them the scale.
    fn read_icons(&mut self, ctx: &mut Ctx) {
        let printer = printer_icon(&ctx.theme);
        self.folder.shell.nav.follow(&[printer], ctx);
        let at = (
            listview::icon_px(ctx.theme.text),
            ctx.icons.scale(),
            printer,
        );
        if self.icons_at == at {
            return;
        }
        if (self.icons_at.1, self.icons_at.2) != (at.1, at.2) {
            let big = reprisekit::controls::detailspane::ICON;
            self.folder.folder_icon = ctx.icons.get(printer, big);
            self.folder.scanner_pane_icon = ctx.icons.get("scanner", big);
            self.icon32 = ctx.icons.get(printer, 32);
            self.warn_icon = Some(ctx.box_icon(repriseapp::WARNING_ICON));
            self.info_icon = Some(ctx.box_icon(repriseapp::INFO_ICON));
            self.question_icon = Some(ctx.box_icon(repriseapp::QUESTION_ICON));
            self.doc_icon = ctx
                .icons
                .get("text-x-generic", 16)
                .or_else(|| ctx.icons.get("x-office-document", 16));
        }
        self.icons_at = at;
        let px = at.0;
        self.row_icon = ctx.icons.get(printer, px);
        self.folder.scanner_icon = ctx
            .icons
            .get("scanner", px)
            .or_else(|| self.row_icon.clone());
        self.folder.refresh(&self.snapshot, self.row_icon.as_ref());
        self.refit = true;
    }

    fn folder_outcome(&mut self, out: folder::Outcome, ctx: &mut Ctx) -> Reply {
        use folder::Outcome as O;
        match out {
            O::None => Reply::none(),
            O::Redraw => Reply::redraw(),
            O::Add => {
                self.open_wizard();
                Reply::redraw_all()
            }
            O::Refresh => {
                self.send(Cmd::Refresh);
                self.list_scanners();
                Reply::redraw()
            }
            O::Open(p) => {
                let raise = self.open_queue(&p).raise();
                Reply {
                    raise,
                    ..Reply::redraw_all()
                }
            }
            O::SetDefault(p) => {
                self.send(Cmd::SetDefault(p));
                Reply::redraw()
            }
            O::Pause(p) => {
                self.send(Cmd::Pause(p));
                Reply::redraw()
            }
            O::Resume(p) => {
                self.send(Cmd::Resume(p));
                Reply::redraw()
            }
            O::CancelAll(p) => {
                self.send(Cmd::CancelAll(p));
                Reply::redraw()
            }
            O::Sharing(p) => self.props_opened(&p, props::SHARING, MAIN),
            O::Properties(p) => self.props_opened(&p, props::GENERAL, MAIN),
            O::Scanner(name) => {
                if let Some(d) = self.folder.scanner(&name) {
                    let title = tr!(
                        "scanner-properties-title",
                        name = self.folder.scanner_label(d)
                    );
                    let body = folder::scanner_details(d).join("\n");
                    let icon = self.info_icon.clone();
                    self.note.inform_over(MAIN, &title, body, icon);
                }
                Reply::redraw_all()
            }
            O::Delete(p) => {
                self.send(Cmd::AskDelete(p));
                Reply::none()
            }
            O::Rename { old, new } => {
                self.start_rename(old, new, None, MAIN, ctx);
                Reply::redraw_all()
            }
            O::BadName(why) => {
                self.notify(None, &tr!("balloon-rename-title"), why);
                Reply::redraw_all()
            }
            O::Spawn(argv) => Reply {
                spawn: vec![argv],
                ..Reply::none()
            },
            O::NotFound(typed) => {
                let text = repriseapp::navrow::panel::not_found(&typed);
                let nav = &mut self.folder.shell.nav;
                self.note
                    .show_over(MAIN, &tray::title(), text, nav.error_icon());
                nav.retype(&typed);
                Reply::redraw_all()
            }
        }
    }

    /// A sheet opened from a queue window stays that window's while it is open, wherever it is
    /// raised from later.
    fn props_opened(&mut self, printer: &str, tab: usize, from: WinId) -> Reply {
        let opened = self.open_props(printer, tab);
        if let Some(Opened::New(sheet)) = opened
            && from != MAIN
        {
            self.sheet_over.insert(sheet, from);
        }
        let raise = opened.and_then(Opened::raise);
        Reply {
            raise,
            ..Reply::redraw_all()
        }
    }

    fn main_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if self.folder.follow_look(&self.snapshot, ctx) {
            self.refit = true;
        }
        if let Event::Pointer(p) = &ev {
            let (out, lit) = self.folder.shell_pointer(p, &self.snapshot, ctx);
            if let Some(out) = out {
                return self.folder_outcome(out, ctx);
            }
            if lit && !matches!(p, PointerInput::Press { .. } | PointerInput::Release { .. }) {
                let reply = self.main_event_list(ev, ctx);
                return Reply::redraw().and(reply);
            }
        }
        if let Some(reply) = self.drag_event(&ev, ctx) {
            return reply;
        }
        if let Event::Pasted(text) | Event::PastedPrimary(text) = &ev {
            let out = self.folder.paste(text, &self.snapshot);
            return self.folder_outcome(out, ctx);
        }
        if let Event::KeyUp(k) = &ev {
            self.folder.key_up(k);
        }
        let clip = match &ev {
            Event::Key(k) => self.folder.clipboard(k, ctx),
            _ => Reply::none(),
        };
        self.main_event_list(ev, ctx).with_clipboard(clip)
    }

    fn main_event_list(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let s = &self.snapshot;
        let out = match ev {
            Event::CloseRequest => return self.close_main(),
            Event::Resized => {
                self.refit = true;
                return Reply::redraw();
            }
            Event::Blink if self.folder.editing() || self.folder.blinks() => {
                return Reply::redraw();
            }
            Event::Focus(on) => {
                self.folder.keyboard(on);
                folder::Outcome::Redraw
            }
            Event::Key(k) => self.folder.key(&k, s, ctx),
            Event::Pointer(PointerInput::Press {
                x, y, button, time, ..
            }) => self
                .folder
                .press(ctx.theme.metrics.click(x, y, time), button, s, ctx),
            Event::Pointer(PointerInput::Motion { x, y }) => self.folder.motion(x, y, ctx),
            Event::Pointer(PointerInput::Release { button, .. }) => {
                self.folder.release(button, ctx)
            }
            Event::Pointer(PointerInput::Leave) => self.folder.leave(ctx),
            Event::Pointer(PointerInput::Scroll { rows, .. }) => self.folder.wheel(rows, ctx),
            Event::Pointer(PointerInput::ScrollAcross { cols, .. }) => {
                self.folder.wheel_across(cols, ctx)
            }
            _ => return Reply::none(),
        };
        self.folder_outcome(out, ctx)
    }

    fn queue_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let s = &self.snapshot;
        let Some(q) = self.queues.get_mut(win) else {
            return Reply::none();
        };
        q.freshen(s);
        let out = match ev {
            Event::CloseRequest => queue::Outcome::Close,
            Event::Resized => {
                self.refit_queues.insert(win);
                return Reply::redraw();
            }
            Event::Key(k) => q.key(&k, s, ctx),
            Event::KeyUp(k) => q.key_up(&k, ctx),
            Event::Pointer(PointerInput::Press {
                x, y, button, time, ..
            }) => {
                if button == BTN_LEFT && q.on_grip(x, y, ctx) {
                    return Reply::resize();
                }
                q.press(ctx.theme.metrics.click(x, y, time), button, s, ctx)
            }
            Event::Pointer(PointerInput::Motion { x, y }) => q.motion(x, y, ctx),
            Event::Pointer(PointerInput::Release { .. }) => q.release(ctx),
            Event::Pointer(PointerInput::Leave) => q.leave(ctx),
            Event::Focus(false) => q.blur(),
            Event::Pointer(PointerInput::Scroll { rows, .. }) => q.wheel(rows, ctx),
            Event::Pointer(PointerInput::ScrollAcross { cols, .. }) => q.wheel_across(cols, ctx),
            _ => return Reply::none(),
        };
        self.queue_outcome(win, out, ctx)
    }

    fn queue_outcome(&mut self, win: WinId, out: queue::Outcome, ctx: &mut Ctx) -> Reply {
        let Some(printer) = self.queues.get(win).map(|q| q.printer.clone()) else {
            return Reply::none();
        };
        use queue::Outcome as O;
        match out {
            O::None => Reply::none(),
            O::Redraw => Reply::redraw(),
            O::Close => {
                self.queues.close(win);
                self.refit_queues.remove(&win);
                self.sync_watching();
                Reply::redraw_all()
            }
            O::Job(id, op) => {
                self.send(Cmd::Job { id, op });
                Reply::redraw()
            }
            O::SetDefault => self.folder_outcome(folder::Outcome::SetDefault(printer), ctx),
            O::Pause => self.folder_outcome(folder::Outcome::Pause(printer), ctx),
            O::Resume => self.folder_outcome(folder::Outcome::Resume(printer), ctx),
            O::CancelAll => self.folder_outcome(folder::Outcome::CancelAll(printer), ctx),
            O::Sharing => self.props_opened(&printer, props::SHARING, win),
            O::Properties => self.props_opened(&printer, props::GENERAL, win),
        }
    }

    fn props_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(p) = self.props.get_mut(win) else {
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => props::Outcome::Close,
            Event::Blink => {
                p.sheet.open_mut().blink(ctx.caret_on);
                return Reply::redraw();
            }
            Event::Pasted(t) => p.paste(t, &self.snapshot),
            ev => match sheet_input(&mut p.sheet, &ev, ctx) {
                Some(e) => p.event(e, &self.snapshot),
                None => return Reply::none(),
            },
        };
        let printer = p.printer.clone();
        match out {
            props::Outcome::None => Reply::none(),
            props::Outcome::Redraw => Reply::redraw(),
            props::Outcome::TestPage => {
                self.send(Cmd::TestPage(printer));
                Reply::redraw()
            }
            props::Outcome::Apply {
                change,
                rename,
                close,
            } => {
                let typed_uri = change.device_uri.clone();
                if !change.is_empty() {
                    self.send(Cmd::Modify {
                        printer: printer.clone(),
                        change,
                    });
                }
                if let Some(new) = rename {
                    self.start_rename(printer, new, typed_uri, win, ctx);
                }
                if close {
                    self.props.close(win);
                    self.sync_watching();
                }
                Reply::redraw_all()
            }
            props::Outcome::BadName(why) => {
                self.notify(Some(&printer), &tr!("balloon-rename-title"), why);
                Reply::redraw_all()
            }
            props::Outcome::Close => {
                self.props.close(win);
                self.sync_watching();
                Reply::redraw_all()
            }
        }
    }

    fn wizard_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(w) = self.wizard.as_mut() else {
            return Reply::none();
        };
        follow_wizard(w, ctx);
        let page = &mut w.page;
        if let Some(r) = formscroll::bar_input(&mut page.fit, &mut page.form, &ev) {
            return r;
        }
        let before = formscroll::focus(&page.form);
        let reply = self.wizard_input(&ev, ctx);
        let Some(w) = self.wizard.as_mut() else {
            return reply;
        };
        follow_wizard(w, ctx);
        let page = &mut w.page;
        formscroll::after_input(&mut page.fit, &mut page.form, &ev, before, reply)
    }

    fn wizard_input(&mut self, ev: &Event, ctx: &mut Ctx) -> Reply {
        let s = &self.snapshot;
        let Some(w) = self.wizard.as_mut() else {
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => addwiz::Outcome::Close,
            Event::Blink => {
                w.page.form.blink(ctx.caret_on);
                return Reply::redraw();
            }
            Event::Pasted(t) => {
                let e = w.page.form.paste(t.clone());
                w.event(e, s)
            }
            ev => match form_input(&mut w.page.form, ev, ctx) {
                Some(e) => w.event(e, s),
                None => addwiz::Outcome::None,
            },
        };
        match out {
            addwiz::Outcome::None => Reply::none(),
            addwiz::Outcome::Redraw => Reply::redraw(),
            addwiz::Outcome::Search { prompt } => {
                self.send(Cmd::Devices { prompt });
                Reply::redraw()
            }
            addwiz::Outcome::Drivers => {
                self.send(Cmd::Ppds);
                Reply::redraw()
            }
            addwiz::Outcome::HaveDisk => {
                let mut host = Host::default();
                host.icons.prime(&mut ctx.icons);
                let dlg = host.open_last(
                    || {
                        std::env::var_os("HOME")
                            .map(std::path::PathBuf::from)
                            .unwrap_or_else(|| "/".into())
                    },
                    FileFields {
                        title: tr!("have-disk-title"),
                        accept_label: tr!("have-disk-open"),
                        mode: DlgMode::Open,
                        multiple: false,
                        filters: vec![tr!("have-disk-filter-ppd"), tr!("have-disk-filter-all")],
                    },
                    ctx.forms().text,
                );
                self.browse = Some((host, dlg));
                Reply::redraw_all()
            }
            addwiz::Outcome::Add {
                wizard,
                printer,
                default,
                test_page,
            } => {
                self.send(Cmd::Add {
                    wizard,
                    printer,
                    default,
                    test_page,
                });
                Reply::redraw()
            }
            addwiz::Outcome::Close => {
                self.close_wizard();
                self.sync_watching();
                Reply::redraw_all()
            }
        }
    }

    fn browse_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some((host, d)) = self.browse.as_mut() else {
            return Reply::none();
        };
        let (text, forms) = (ctx.text.clone(), ctx.forms());
        match host.drive(d, &ev, &text, &forms, ctx) {
            Driven::Reply(r) => *r,
            Driven::Cancelled => {
                self.browse = None;
                Reply::redraw_all()
            }
            Driven::Picked(path) => {
                self.browse = None;
                if let Some(w) = &mut self.wizard {
                    w.file_in(path, &self.snapshot);
                }
                Reply::redraw_all()
            }
        }
    }

    fn confirm_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        match self.confirm.event(win, &ev, &ctx.text, &self.forms) {
            Answer::None => Reply::none(),
            Answer::Redraw => Reply::redraw(),
            Answer::Closed(ask, button) => {
                match ask {
                    Ask::Delete(printer) if button == Some(0) => self.send(Cmd::Delete(printer)),
                    Ask::Rename { old, new } if button == Some(0) => {
                        self.ports_after = Some(new.clone());
                        self.rename(old, new, None);
                    }
                    _ => {}
                }
                Reply::redraw_all()
            }
        }
    }

    fn focused_edit(&self, win: WinId) -> Option<form::FocusedEdit<'_>> {
        match win {
            WIZARD => self.wizard.as_ref()?.page.form.focused_edit(),
            _ => self.props.get(win)?.sheet.open().focused_edit(),
        }
    }
}

/// A first fit and an error with new text scroll to the error; any other refit keeps the scroll.
fn follow_wizard(w: &mut addwiz::AddWizard, ctx: &Ctx) {
    let first = !w.page.fit.fitted();
    let refit = formscroll::follow(&mut w.page.fit, &mut w.page.form, ctx);
    let moved = std::mem::take(&mut w.error_moved);
    if moved && !refit {
        formscroll::refit(&mut w.page.fit, &mut w.page.form, ctx);
    }
    if (refit && first) || moved {
        w.show_error();
    }
}

impl App for PrintersApp {
    fn title(&self) -> String {
        tray::title()
    }

    fn app_id(&self) -> String {
        "reprise.printers".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        self.forms.text.size(folder::CLIENT)
    }

    fn children(&self) -> Vec<Child> {
        let mut out = Vec::new();
        for (id, q) in self.queues.iter() {
            out.push(Child {
                id,
                title: q.title(&self.snapshot),
                size: self.forms.text.size(queue::CLIENT),
                fixed: false,
                modal: false,
            });
        }
        for (id, p) in self.props.iter() {
            out.push(Child {
                id,
                title: p.window_title(),
                size: self.forms.text.size(props::CLIENT),
                fixed: true,
                modal: false,
            });
        }
        if self.wizard.is_some() {
            out.push(Child {
                id: WIZARD,
                title: tr!("wizard-window-title"),
                size: self.forms.text.size(wizard::CLIENT),
                fixed: true,
                modal: false,
            });
        }
        if let Some((_, d)) = &self.browse {
            out.push(Child {
                id: BROWSE,
                title: tr!("have-disk-title"),
                size: d.client(),
                fixed: false,
                modal: true,
            });
        }
        if let Some(text) = &self.text {
            out.extend(self.confirm.child(text, &self.forms));
            out.extend(self.note.child(text, &self.forms));
        }
        out
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.fonts();
        let first = tray::shown(&self.snapshot, &self.user);
        match tray::start(waker.clone(), first.clone()).or_exit(self.tray_only) {
            Ok(Some((t, msgs))) => {
                self.tray = Some(t);
                self.msgs = Some(msgs);
                self.tray_state = Some(first);
            }
            Ok(None) => {}
            Err(code) => return repriseapp::Start::Exit(code),
        }
        self.waker = Some(waker.clone());
        let (rx, handle) = worker::start(waker);
        self.rx = Some(rx);
        self.worker = Some(handle);
        self.sync_watching();
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.text = Some(ctx.text.clone());
        self.forms = ctx.forms();
        if matches!(ev, Event::Wake) {
            return self.wake();
        }
        if self.scanners_due() && self.waker.is_some() {
            self.list_scanners();
        }
        self.read_icons(ctx);
        if let Some(icon) = &self.doc_icon {
            for q in self.queues.values_mut().filter(|q| q.icon.is_none()) {
                q.icon = Some(Rc::new(icon.clone()));
                q.refresh(&self.snapshot);
            }
        }
        let clip = form_clipboard(self.focused_edit(win), &ev);
        let reply = match win {
            _ if self.queues.get(win).is_some() => self.queue_event(win, ev, ctx),
            _ if self.props.get(win).is_some() => self.props_event(win, ev, ctx),
            WIZARD => self.wizard_event(ev, ctx),
            BROWSE => self.browse_event(ev, ctx),
            w if self.confirm.owns(w) => self.confirm_event(w, ev, ctx),
            w if self.note.owns(w) => self.note.event(w, &ev, &ctx.text, &self.forms),
            _ => self.main_event(ev, ctx),
        };
        self.withdraw_orphans();
        reply.with_clipboard(clip)
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.text = Some(ctx.text.clone());
        let forms = ctx.forms();
        let px = forms.fonts.size_px;
        let paint = Paint {
            s: 1,
            ..forms.paint()
        };
        match win {
            _ if let Some(q) = self.queues.get_mut(win) => {
                if self.refit_queues.remove(&win) {
                    q.fit_columns(ctx);
                }
                q.draw(c, ctx);
            }
            _ if let Some(p) = self.props.get(win) => {
                c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
                propsheet::draw(c, &ctx.text, &paint, &p.sheet, true, px);
            }
            WIZARD => {
                if let Some(w) = &mut self.wizard {
                    follow_wizard(w, ctx);
                    w.draw(c, &paint, &ctx.text, px);
                }
            }
            BROWSE => {
                if let Some((_, d)) = &self.browse {
                    let (w, h) = d.client();
                    let paint = Paint {
                        s: 1,
                        ..forms.paint()
                    };
                    d.draw(
                        c,
                        &ctx.text,
                        &paint,
                        Rect::new(0, 0, w, h),
                        forms.fonts.size_px,
                    );
                }
            }
            w if self.confirm.owns(w) => self.confirm.draw(c, &forms, &ctx.text),
            w if self.note.owns(w) => self.note.draw(c, &forms, &ctx.text),
            _ => {
                if self.folder.follow_look(&self.snapshot, ctx) {
                    self.refit = true;
                }
                self.shell_min_w = folder::Folder::min_width(ctx);
                if std::mem::take(&mut self.refit) {
                    self.folder.fit_columns(ctx);
                }
                if let Some(n) = self.select.take() {
                    if self.snapshot.printer(&n).is_some() {
                        self.folder.select_name(&n, ctx, &self.snapshot);
                    } else {
                        self.select = Some(n);
                    }
                }
                self.folder.draw(c, ctx);
            }
        }
    }
}

impl repriseapp::Extended for PrintersApp {
    fn follow_scale(&mut self, win: WinId, _scale: i32, ctx: &mut Ctx) {
        if win == MAIN {
            self.read_icons(ctx);
        }
    }

    fn hidden(&self) -> bool {
        self.hidden
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        if let Some(over) = self.note.parent(win) {
            return Some(over);
        }
        if let Some(&queue) = self.sheet_over.get(&win) {
            return Some(queue);
        }
        // Rename? covers the sheet it was asked from while that sheet is open, else the folder.
        match self.confirm.parent(win) {
            Some(sheet) if self.props.get(sheet).is_some() => Some(sheet),
            _ => Some(MAIN),
        }
    }

    /// The Browse dialog resizes, down to its opening size; under the shell layout the folder
    /// keeps its nav row whole.
    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
        match &self.browse {
            Some((_, d)) if win == BROWSE => Some(d.min_client()),
            _ if win == MAIN => self.shell_min_w.map(|w| (w, 1)),
            _ => None,
        }
    }

    /// Under the shell layout the nav row names the window.
    fn bare_caption(&self, win: WinId, theme: &Theme) -> bool {
        win == MAIN && folder::Folder::bare_caption(theme)
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        let px = forms.fonts.size_px;
        match win {
            _ if let Some(q) = self.queues.get(win) => q.access(tree, ctx),
            _ if let Some(p) = self.props.get(win) => {
                oneshot::access_sheet(&p.sheet, tree, &ctx.text, px);
            }
            WIZARD => {
                if let Some(w) = &mut self.wizard {
                    follow_wizard(w, ctx);
                    w.access(tree, &ctx.text, px);
                }
            }
            BROWSE => {
                if let Some((_, d)) = &self.browse {
                    let (w, h) = d.client();
                    d.access(
                        tree,
                        Rect::new(0, 0, w, h),
                        &ctx.text,
                        ctx.forms().fonts.size_px,
                    );
                }
            }
            w if self.confirm.owns(w) => self.confirm.access(tree, &ctx.text, &forms),
            w if self.note.owns(w) => self.note.access(tree, &ctx.text, &forms),
            _ => self.folder.access(tree, ctx),
        }
    }

    fn reader(&mut self, win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        match (win, act) {
            (_, repriseapp::Reader::Reveal { row, .. }) if self.queues.get(win).is_some() => {
                self.queues.get_mut(win).is_some_and(|q| q.reveal(row, ctx))
            }
            (repriseapp::MAIN, repriseapp::Reader::Reveal { row, .. }) => {
                self.folder.reveal(row, ctx)
            }
            (WIZARD, act) if let Some(w) = self.wizard.as_mut() => {
                formscroll::reader(Some(&mut w.page.fit), &mut w.page.form, act, ctx)
            }
            _ => repriseapp::reader_forms(self, win, act, ctx),
        }
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win == repriseapp::MAIN {
            return Some(self.folder.popup());
        }
        if self.queues.get(win).is_some() {
            return self.queues.get_mut(win).map(queue::Queue::popup);
        }
        repriseapp::reader_popup(self, win, ctx)
    }

    fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        let form = match win {
            WIZARD => &mut self.wizard.as_mut()?.page.form,
            _ => self.props.get_mut(win)?.sheet.open_mut(),
        };
        Some(DropForm { form, px: None })
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        let (host, dlg) = self.browse.as_mut().filter(|_| win == BROWSE)?;
        Some(FileDrop { dlg, host })
    }
}

pub fn main(args: Vec<std::ffi::OsString>) {
    repriseapp::applet_main(&args, PrintersApp::new);
}

#[cfg(test)]
mod tests {
    use super::*;
    use repriseapp::Extended;

    pub(crate) fn test_ctx(size: (i32, i32)) -> Ctx {
        Ctx::new(
            reprisekit::theme::Theme::default(),
            reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::Waker::noop(),
        )
        .with_size(size)
    }

    #[test]
    fn a_printed_pdfs_balloon_offers_open_and_show_in_folder() {
        let labels = [pdfout::Button::Open, pdfout::Button::OpenFolder].map(button_label);
        assert_eq!(labels, ["Open", "Show in Folder"]);
    }

    #[test]
    fn form_windows_open_at_the_text_size() {
        let mut app = PrintersApp::default();
        app.open_wizard();
        app.snapshot.printers.push(cups::Printer {
            name: "Laser".into(),
            ..Default::default()
        });
        let props = app.open_props("Laser", props::GENERAL).unwrap().id();
        let mut ctx = test_ctx(folder::CLIENT).with_text_size(150);
        app.event(repriseapp::MAIN, Event::Blink, &mut ctx);
        let size = |id| {
            app.children()
                .into_iter()
                .find(|c| c.id == id)
                .unwrap()
                .size
        };
        assert_eq!(size(WIZARD), (768, 556));
        assert_eq!(size(props), (587, 680));
    }

    #[test]
    fn a_wizard_cut_short_keeps_its_buttons_in_it_and_tabs_through_its_scrolled_body() {
        let mut app = PrintersApp::default();
        app.open_wizard();
        let mut ctx = test_ctx((768, 464)).with_text_size(150);
        app.event(WIZARD, Event::Blink, &mut ctx);
        let u = ctx.forms().text;
        let page = &app.wizard.as_ref().unwrap().page;
        assert!(page.fit.scrolls(&page.form));
        for id in [wizard::BACK, wizard::NEXT, wizard::CANCEL] {
            let r = u.rect(page.form.item(id).unwrap().rect);
            assert!(r.bottom() <= 464, "{id} {r:?} inside the client");
        }
        let tab = Event::Key(repriseapp::KeyInput {
            sym: reprisekit::textedit::keysym::TAB,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        });
        let mut scrolled = false;
        for _ in 0..8 {
            app.event(WIZARD, tab.clone(), &mut ctx);
            let page = &app.wizard.as_ref().unwrap().page;
            scrolled |= page.fit.offset().1 > 0;
            let clip = page.fit.clip(&page.form);
            let i = page.form.focus().unwrap();
            let it = &page.form.items[i];
            if ![wizard::BACK, wizard::NEXT, wizard::CANCEL].contains(&it.id) {
                let r = page.form.focus_part_px().unwrap();
                assert_eq!(clip.intersect(&r), r, "{} shows in the view", it.id);
            }
        }
        assert!(scrolled, "a control below the fold scrolled the body");
        let mut c = Canvas::new(768, 464);
        app.draw(WIZARD, &mut c, &ctx);
        let page = &mut app.wizard.as_mut().unwrap().page;
        let again = formscroll::follow(&mut page.fit, &mut page.form, &ctx);
        assert!(!again, "a draw leaves the fit as it was");
    }

    #[test]
    fn a_refit_keeps_the_scroll_and_only_a_first_fit_shows_the_cupsd_error() {
        let mut app = PrintersApp::default();
        app.open_wizard();
        let w = app.wizard.as_mut().unwrap();
        w.add_failed("The printer refused the queue.", &app.snapshot);
        let mut ctx = test_ctx((994, 464)).with_text_size(200);
        app.event(WIZARD, Event::Blink, &mut ctx);
        let page = &mut app.wizard.as_mut().unwrap().page;
        assert!(page.fit.offset().1 > 0, "the first fit shows the error");
        page.fit.wheel(&mut page.form, -1000);
        assert_eq!(page.fit.offset().1, 0);
        ctx.size = (994, 470);
        app.event(WIZARD, Event::Blink, &mut ctx);
        let page = &app.wizard.as_ref().unwrap().page;
        assert_eq!(page.fit.client(), (994, 470), "the resize refit the page");
        assert_eq!(
            page.fit.offset().1,
            0,
            "the refit keeps the body at its top"
        );

        let w = app.wizard.as_mut().unwrap();
        w.say("A printer named Office_Jet already exists.".into());
        app.event(WIZARD, Event::Blink, &mut ctx);
        let page = &app.wizard.as_ref().unwrap().page;
        assert!(page.fit.offset().1 > 0, "a new error scrolls into view");
    }

    #[test]
    fn enter_in_the_name_field_keeps_a_taken_name_error_in_view() {
        let mut app = PrintersApp {
            snapshot: Snapshot {
                running: true,
                printers: vec![cups::Printer {
                    name: "Office_Jet".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        app.open_wizard();
        let w = app.wizard.as_mut().unwrap();
        let s = &app.snapshot;
        let edit = |w: &mut addwiz::AddWizard, id, t: &str| {
            if let Some(form::Control::Edit { edit, .. }) =
                w.page.form.item_mut(id).map(|i| &mut i.control)
            {
                *edit = reprisekit::textedit::TextEdit::new(t, false);
            }
            w.event(form::Event::Changed(id), s);
        };
        w.devices_in(Ok(Vec::new()));
        edit(w, addwiz::ADDRESS, "printer.lan");
        w.event(form::Event::Pressed(wizard::NEXT), s);
        edit(w, addwiz::NAME, "Office_Jet");
        let mut ctx = test_ctx((994, 464)).with_text_size(200);
        app.event(WIZARD, Event::Blink, &mut ctx);
        let page = &app.wizard.as_ref().unwrap().page;
        let focused = page.form.focus().map(|i| page.form.items[i].id);
        assert_eq!(focused, Some(addwiz::NAME));
        assert_eq!(page.fit.offset().1, 0);
        let enter = Event::Key(repriseapp::KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        });
        app.event(WIZARD, enter, &mut ctx);
        let page = &app.wizard.as_ref().unwrap().page;
        let form = &page.form;
        let at = |id| form.units().rect(form.flowed(form.item(id).unwrap()));
        let (name, r, clip) = (at(addwiz::NAME), at(addwiz::ERROR), page.fit.clip(form));
        assert!(
            r.bottom() - name.y > clip.height,
            "the name and the error never both show"
        );
        assert!(
            clip.intersect(&r).height > 0,
            "the error {r:?} shows in {clip:?}"
        );
    }

    #[test]
    fn have_disk_shrinks_back_to_the_dialog_minimum() {
        let mut app = PrintersApp::default();
        let mut d = FileDlg::new(
            FileFields {
                title: "Have Disk".into(),
                accept_label: "Open".into(),
                mode: DlgMode::Open,
                multiple: false,
                filters: vec!["Printer Drivers (*.ppd)".into()],
            },
            Vec::new(),
        );
        d.set_size((800, 600));
        let min = d.min_client();
        assert!(min.0 < 800 && min.1 < 600, "{min:?}");
        app.browse = Some((Host::default(), d));
        assert_eq!(app.min_size(BROWSE), Some(min));
        assert_eq!(app.min_size(WIZARD), None);
    }

    #[test]
    fn the_folder_and_the_queue_open_at_the_text_size() {
        let mut app = PrintersApp::default();
        assert_eq!(app.initial_size(), folder::CLIENT);
        let queue = app.open_queue("Laser").id();
        let mut ctx = test_ctx(folder::CLIENT).with_text_size(200);
        app.event(repriseapp::MAIN, Event::Blink, &mut ctx);
        let twice = |(w, h): (i32, i32)| (2 * w, 2 * h);
        assert_eq!(app.initial_size(), twice(folder::CLIENT));
        let queue = app.children().into_iter().find(|c| c.id == queue);
        assert_eq!(queue.map(|c| c.size), Some(twice(queue::CLIENT)));
    }

    #[test]
    fn every_column_title_fits_its_header() {
        fn header_over<R: listview::Rows>(
            name: &str,
            view: &listview::ListView<R>,
            theme: &reprisekit::theme::Theme,
            text: &reprisekit::text::TextRenderer,
        ) -> Vec<(String, &'static str, i32)> {
            let p = reprisekit::look::Paint {
                s: 1,
                ..theme.paint()
            };
            let r = reprisekit::raster::Rect::new(0, 0, 900, 400);
            let lay = listview::layout(view, r, &theme.controls());
            let over = listview::header_overflows(view, &lay, text, &p, theme.fonts.size_px);
            (over.into_iter())
                .map(|(ci, by)| (format!("{name} {}", view.columns[ci].title), "header", by))
                .collect()
        }
        let over = reprisekit::interfaces::overflows(|_, theme, text| {
            let mut over = header_over("folder", &folder::Folder::new().list.view, theme, text);
            let queue = queue::Queue::new("Laser");
            over.extend(header_over("queue", &queue.list.view, theme, text));
            over
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// A theme with the printer icon as a flat square at 16, 24, 32 and 48 px.
    fn printer_theme(root: &std::path::Path) -> reprisekit::icontheme::IconCache {
        let theme = root.join("flat");
        let dirs = [
            "16x16/devices",
            "24x24/devices",
            "32x32/devices",
            "48x48/devices",
        ];
        let mut index = format!("[Icon Theme]\nName=Flat\nDirectories={}\n", dirs.join(","));
        for (d, px) in dirs.iter().zip([16u32, 24, 32, 48]) {
            index += &format!("\n[{d}]\nSize={px}\nType=Fixed\n");
            std::fs::create_dir_all(theme.join(d)).expect("mkdir");
            let mut c = Canvas::new(px, px);
            c.pixels.fill(0xff20_8040);
            let png = reprisekit::raster::to_png(&c);
            std::fs::write(theme.join(d).join(format!("{PRINTER_ICON}.png")), &png).expect("write");
        }
        std::fs::write(theme.join("index.theme"), index).expect("write");
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
            "flat",
            &[root.to_path_buf()],
        ))
    }

    #[test]
    fn the_rows_and_the_crumbs_wear_icons_at_the_text_size() {
        let root = tempfile::tempdir().expect("a temp dir");
        let mut app = PrintersApp::default();
        app.snapshot.running = true;
        app.snapshot.printers.push(cups::Printer {
            name: "Laser".into(),
            ..Default::default()
        });
        let mut ctx = test_ctx(folder::CLIENT);
        ctx.icons = printer_theme(root.path());
        let row = |app: &PrintersApp| app.folder.list.view.rows[0].icon.as_ref().map(|c| c.width);
        let crumb = |app: &PrintersApp| app.folder.shell.nav.row.crumbs.icon().map(|c| c.width);
        app.follow_scale(MAIN, 1, &mut ctx);
        assert_eq!((row(&app), crumb(&app)), (Some(16), Some(16)));
        ctx.theme = ctx.theme.with_text_size(200);
        app.follow_scale(MAIN, 1, &mut ctx);
        let field = reprisekit::controls::addressbar::field_icon_px(ctx.theme.text) as u32;
        assert_eq!(row(&app), Some(32), "the rows grow with the text");
        assert_eq!(
            crumb(&app),
            Some(field),
            "the crumbs' icon grows with its field"
        );
        ctx.icons.set_scale(2);
        app.follow_scale(MAIN, 2, &mut ctx);
        let scale = app.folder.list.view.rows[0]
            .icon
            .as_ref()
            .map(|c| c.scale());
        assert_eq!(scale, Some(2), "fetched again at the new scale");
    }

    #[test]
    fn under_glass_the_printer_pictures_are_glass_s_printer() {
        use reprisekit::icontheme::GLASS_PRINTER_ICON;
        use reprisekit::interface::Interface;
        let mut app = PrintersApp::default();
        app.snapshot.running = true;
        app.snapshot.printers.push(cups::Printer {
            name: "Laser".into(),
            ..Default::default()
        });
        let mut ctx = test_ctx(folder::CLIENT);
        let shown = |app: &PrintersApp| {
            (
                app.folder.folder_icon.clone(),
                app.folder.shell.nav.row.crumbs.icon().cloned(),
                app.folder.list.view.rows[0].icon.as_deref().cloned(),
            )
        };
        let asked = |ctx: &mut Ctx, name: &str| {
            let field = reprisekit::controls::addressbar::field_icon_px(ctx.theme.text);
            let row = listview::icon_px(ctx.theme.text);
            let big = reprisekit::controls::detailspane::ICON;
            (
                ctx.icons.get(name, big),
                ctx.icons.get(name, field),
                ctx.icons.get(name, row),
            )
        };
        app.follow_scale(MAIN, 1, &mut ctx);
        assert_eq!(
            shown(&app),
            asked(&mut ctx, PRINTER_ICON),
            "Classic's printer"
        );
        ctx.theme = reprisekit::interfaces::theme_for(Interface::Glass);
        app.follow_scale(MAIN, 1, &mut ctx);
        let glass = asked(&mut ctx, GLASS_PRINTER_ICON);
        assert_ne!(glass, asked(&mut ctx, PRINTER_ICON));
        assert_eq!(
            shown(&app),
            glass,
            "Glass's printer once the look turns Glass"
        );
    }

    #[test]
    fn the_handoff_waits_for_the_wake_that_shows_the_window() {
        let handoff = reprisebus::instance::Handoff {
            token: Some("t".into()),
            by_key: true,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = PrintersApp {
            tray: Some(reprisetray::TrayHandle::holding(handoff.clone())),
            msgs: Some(rx),
            hidden: true,
            ..PrintersApp::default()
        };
        assert_eq!(app.wake().activate, None);
        tx.send(reprisetray::Msg::Activate(0, 0)).unwrap();
        assert_eq!(app.wake().activate, Some((repriseapp::MAIN, handoff)));
    }

    #[test]
    fn the_folder_looks_for_scanners_again_each_time_it_shows() {
        let handoff = reprisebus::instance::Handoff {
            token: None,
            by_key: false,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = PrintersApp {
            tray: Some(reprisetray::TrayHandle::holding(handoff)),
            msgs: Some(rx),
            scanners_asked: true,
            ..PrintersApp::default()
        };
        assert!(!app.scanners_due(), "shown, the folder looked already");
        app.close_main();
        assert!(!app.scanners_due(), "hidden, the folder does not look");
        tx.send(reprisetray::Msg::Activate(0, 0)).unwrap();
        app.wake();
        assert!(app.scanners_due(), "shown again, the folder looks again");
    }

    #[test]
    fn a_raise_that_opens_a_queue_hands_its_token_to_the_queue_window() {
        let handoff = reprisebus::instance::Handoff {
            token: Some("t".into()),
            by_key: false,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = PrintersApp {
            tray: Some(reprisetray::TrayHandle::holding(handoff.clone())),
            msgs: Some(rx),
            hidden: true,
            user: "u".into(),
            snapshot: cups::Snapshot {
                printers: vec![cups::Printer {
                    name: "Laser".into(),
                    ..Default::default()
                }],
                jobs: vec![cups::Job {
                    printer: "Laser".into(),
                    owner: "u".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..PrintersApp::default()
        };
        tx.send(reprisetray::Msg::Activate(0, 0)).unwrap();
        let activate = app.wake().activate;
        let queue = app.queues.of("Laser").expect("the Laser queue opened");
        assert_eq!(activate, Some((queue, handoff)));
    }

    pub(crate) fn two_printers() -> PrintersApp {
        let printer = |name: &str| cups::Printer {
            name: name.into(),
            ..Default::default()
        };
        PrintersApp {
            snapshot: cups::Snapshot {
                printers: vec![printer("Laser"), printer("Inkjet")],
                running: true,
                ..Default::default()
            },
            ..PrintersApp::default()
        }
    }

    #[test]
    fn a_problem_balloon_goes_out_after_the_tray_shows_the_job() {
        use reprisetray::Seen;
        let (tray, sent) = reprisetray::TrayHandle::recording();
        let mut app = PrintersApp {
            tray: Some(tray),
            user: "me".into(),
            ..two_printers()
        };
        app.push_tray();
        sent.stream();
        let mut s = app.snapshot.clone();
        s.printers[0].state = PrinterState::Stopped;
        s.printers[0].reasons = vec!["media-empty-error".into()];
        s.jobs.push(cups::Job {
            printer: "Laser".into(),
            owner: "me".into(),
            ..Default::default()
        });
        app.snapshot_in(s);
        let stream = sent.stream();
        assert!(
            matches!(&stream[..], [Seen::State(_), Seen::Balloon(t)] if *t == tr!("balloon-problem-title")),
            "the tray's new state, then the balloon: {stream:?}"
        );
    }

    #[test]
    fn a_document_a_cups_pdf_queue_wrote_gets_a_balloon_naming_the_pdf_with_its_buttons() {
        let (tray, sent) = reprisetray::TrayHandle::recording();
        let mut app = PrintersApp {
            tray: Some(tray),
            user: "me".into(),
            ..two_printers()
        };
        let job = cups::Job {
            printer: "PDF".into(),
            name: "list.txt".into(),
            owner: "me".into(),
            state: JobState::Completed,
            ..Default::default()
        };
        let written = pdfout::Written {
            folder: "/var/spool/cups-pdf/me".into(),
            file: Some(pdfout::Pdf::at("/var/spool/cups-pdf/me/list.pdf")),
        };
        app.job_ended(job.clone(), Some(written.clone()));
        assert_eq!(sent.stream().len(), 1, "one balloon");
        assert!(matches!(
            &app.balloons[..],
            [Balloon::Pdf { printer, written: w }] if *w == written && printer == "PDF"
        ));
        assert_eq!(
            pdf_body("list.txt", "PDF", &written),
            "list.txt was printed on PDF as /var/spool/cups-pdf/me/list.pdf."
        );
        let folder = pdfout::Written {
            file: None,
            ..written
        };
        assert_eq!(
            pdf_body("list.txt", "PDF", &folder),
            "list.txt was printed on PDF into /var/spool/cups-pdf/me."
        );
        assert_eq!(
            tray::translate(
                reprisetray::Msg::BalloonButton(0, 1),
                &app.snapshot,
                &app.user
            ),
            Some(tray::TrayMsg::BalloonButton(0, 1))
        );
        app.job_ended(job, None);
        assert!(
            matches!(&app.balloons[1], Balloon::Queue(p) if p == "PDF"),
            "with no PDF to name, the balloon opens the queue"
        );
    }

    #[test]
    fn every_control_in_the_folder_and_a_queue_has_a_name_under_every_interface() {
        use reprisekit::interface::Interface;
        let mut app = two_printers();
        let mut ctx = test_ctx(folder::CLIENT);
        app.folder_outcome(folder::Outcome::Open("Laser".into()), &mut ctx);
        let mut found = Vec::new();
        let children: Vec<_> = app.children().into_iter().map(|c| c.id).collect();
        assert!(!children.is_empty(), "Laser's queue is open");
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            ctx.theme = reprisekit::interfaces::theme_for(i);
            for &win in std::iter::once(&MAIN).chain(&children) {
                let mut tree = Tree::window("Printers", ctx.size);
                Extended::access(&mut app, win, &mut tree, &ctx);
                assert!(tree.pushed() > 1, "{i:?} {win:?} pushes its controls");
                found.extend(
                    tree.unnamed()
                        .into_iter()
                        .map(|n| format!("{i:?} {win:?}: {n}")),
                );
            }
        }
        assert_eq!(found, Vec::<String>::new());
    }

    #[test]
    fn two_printers_show_two_queues_and_two_property_sheets() {
        let mut app = two_printers();
        let mut ctx = test_ctx(folder::CLIENT);
        for p in ["Laser", "Inkjet"] {
            app.folder_outcome(folder::Outcome::Open(p.into()), &mut ctx);
            app.folder_outcome(folder::Outcome::Properties(p.into()), &mut ctx);
        }
        let ids: HashSet<WinId> = app.children().into_iter().map(|c| c.id).collect();
        assert_eq!(ids.len(), 4, "every window has its own id");
    }

    #[test]
    fn a_scanner_s_properties_open_a_box_naming_it() {
        let mut app = two_printers();
        let mut ctx = test_ctx(folder::CLIENT);
        let d = repriseapp::scan::Device {
            name: "test:0".into(),
            vendor: "Noname".into(),
            model: "frontend-tester".into(),
            kind: "virtual device".into(),
        };
        let snapshot = app.snapshot.clone();
        app.text = Some(ctx.text.clone());
        app.folder.set_scanners(vec![d], &snapshot);
        app.folder_outcome(folder::Outcome::Scanner("gone:1".into()), &mut ctx);
        assert_eq!(
            app.note.win(),
            None,
            "a scanner no longer listed opens nothing"
        );
        app.folder_outcome(folder::Outcome::Scanner("test:0".into()), &mut ctx);
        let box_ = app
            .children()
            .into_iter()
            .find(|c| Some(c.id) == app.note.win());
        assert_eq!(
            box_.map(|c| c.title),
            Some("frontend-tester Properties".to_string())
        );
    }

    #[test]
    fn reopening_a_printer_s_window_raises_it_and_keeps_the_others() {
        let mut app = two_printers();
        let mut ctx = test_ctx(folder::CLIENT);
        let open = |app: &mut PrintersApp, out, ctx: &mut Ctx| app.folder_outcome(out, ctx).raise;
        assert_eq!(
            open(&mut app, folder::Outcome::Open("Laser".into()), &mut ctx),
            None
        );
        assert_eq!(
            open(&mut app, folder::Outcome::Open("Inkjet".into()), &mut ctx),
            None
        );
        let laser = app.queues.of("Laser");
        assert_eq!(
            open(&mut app, folder::Outcome::Open("Laser".into()), &mut ctx),
            laser
        );
        open(
            &mut app,
            folder::Outcome::Properties("Laser".into()),
            &mut ctx,
        );
        let sheet = app.props.of("Laser");
        let again = open(&mut app, folder::Outcome::Sharing("Laser".into()), &mut ctx);
        assert_eq!(again, sheet);
        assert_eq!(app.children().len(), 3);
    }

    #[test]
    fn closing_one_queue_leaves_the_other_open() {
        let mut app = two_printers();
        let laser = app.open_queue("Laser").id();
        let inkjet = app.open_queue("Inkjet").id();
        let mut ctx = test_ctx(queue::CLIENT);
        app.event(laser, Event::CloseRequest, &mut ctx);
        assert!(app.queues.get(laser).is_none());
        assert_eq!(app.queues.of("Inkjet"), Some(inkjet));
    }

    fn question(app: &PrintersApp) -> Option<(&Ask, WinId)> {
        Some((app.confirm.up()?.1, app.confirm.win()?))
    }

    #[test]
    fn renaming_an_smb_queue_asks_first_then_opens_its_ports_tab() {
        let mut app = two_printers();
        app.snapshot.printers[0].device_uri = "smb://server/q".into();
        let (worker, sent) = worker::Handle::channel();
        app.worker = Some(worker);
        let mut ctx = test_ctx(folder::CLIENT);
        let rename = |old: &str| folder::Outcome::Rename {
            old: old.into(),
            new: format!("{old}_2"),
        };
        app.folder_outcome(rename("Inkjet"), &mut ctx);
        assert!(app.confirm.is_empty(), "an address without a password");
        app.folder_outcome(rename("Laser"), &mut ctx);
        let (ask, win) = question(&app).expect("the question");
        assert!(matches!(ask, Ask::Rename { .. }));
        let w = app.confirm.child(&ctx.text, &ctx.forms()).unwrap().size.0;
        let cap = reprisekit::controls::msgbox::WRAP_W;
        assert!(w <= cap, "the question wraps at {cap}, not {w}");
        let renames = |sent: &Receiver<Cmd>| {
            sent.try_iter()
                .filter_map(|c| match c {
                    Cmd::Rename { new, .. } => Some(new),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(renames(&sent), ["Inkjet_2"], "Laser's is not sent yet");
        let enter = repriseapp::KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        };
        app.confirm_event(win, Event::Key(enter), &ctx);
        assert!(app.confirm.is_empty());
        assert_eq!(renames(&sent), ["Laser_2"]);
        let mut s = app.snapshot.clone();
        s.printers[0].name = "Laser_2".into();
        let renamed = Msg::Renamed {
            old: "Laser".into(),
            new: "Laser_2".into(),
            made: true,
        };
        worker_says(&mut app, [renamed, Msg::Snapshot(s)]);
        let sheet = app
            .props
            .by_printer_mut("Laser_2")
            .expect("Properties opened");
        assert_eq!(sheet.sheet.tabs.open, props::PORTS);
        assert_eq!(app.ports_after, None);
    }

    #[test]
    fn a_rename_with_its_address_typed_does_not_ask() {
        let mut app = two_printers();
        app.snapshot.printers[0].device_uri = "smb://server/q".into();
        let (worker, sent) = worker::Handle::channel();
        app.worker = Some(worker);
        let mut ctx = test_ctx(folder::CLIENT);
        app.start_rename(
            "Laser".into(),
            "Office".into(),
            Some("smb://u:p@server/q".into()),
            MAIN,
            &mut ctx,
        );
        assert!(app.confirm.is_empty());
        assert!(matches!(
            &sent.try_iter().collect::<Vec<_>>()[..],
            [Cmd::Rename { new, device_uri: Some(_), .. }] if new == "Office"
        ));
    }

    #[test]
    fn apply_is_shielded_on_open_and_new_sheets_once_changes_ask_for_an_administrator() {
        let mut app = two_printers();
        let shielded = |app: &PrintersApp, printer: &str| {
            let p = app
                .props
                .get(app.props.of(printer).expect("sheet"))
                .expect("sheet");
            (p.sheet.pages.iter()).all(|pg| pg.item(propsheet::APPLY).expect("Apply").shield)
        };
        app.open_props("Laser", props::GENERAL);
        assert!(!shielded(&app, "Laser"), "no shield until the worker says");
        let any = cups::Prompts {
            any: true,
            ..Default::default()
        };
        worker_says(&mut app, [Msg::AdminPrompts(any)]);
        assert!(shielded(&app, "Laser"), "the open sheet");
        app.open_props("Inkjet", props::GENERAL);
        assert!(shielded(&app, "Inkjet"), "a sheet opened after");
        worker_says(&mut app, [Msg::AdminPrompts(Default::default())]);
        assert!(!shielded(&app, "Laser") && !shielded(&app, "Inkjet"));
    }

    #[test]
    fn a_question_up_when_the_prompts_arrive_takes_the_shield() {
        let mut app = two_printers();
        app.ask_delete("Laser".into());
        let yes = |app: &PrintersApp| app.confirm.up().expect("the question").0.fields.shield[0];
        assert!(!yes(&app));
        let any = cups::Prompts {
            any: true,
            ..Default::default()
        };
        worker_says(&mut app, [Msg::AdminPrompts(any)]);
        assert!(yes(&app));
    }

    #[test]
    fn a_rename_asked_while_delete_is_up_waits_and_each_answer_acts_on_its_own_printer() {
        let mut app = two_printers();
        app.snapshot.printers[1].device_uri = "smb://server/q".into();
        let (worker, sent) = worker::Handle::channel();
        app.worker = Some(worker);
        let mut ctx = test_ctx(folder::CLIENT);
        let sheet = app.open_props("Inkjet", props::GENERAL).unwrap().id();
        app.folder_outcome(folder::Outcome::Delete("Laser".into()), &mut ctx);
        assert!(question(&app).is_none(), "the worker checks first");
        let sent = move || sent.try_iter().collect::<Vec<Cmd>>();
        assert!(
            sent()
                .iter()
                .any(|c| matches!(c, Cmd::AskDelete(p) if p == "Laser")),
            "Delete asks the worker whether the account may change printers"
        );
        worker_says(&mut app, [Msg::AskDelete("Laser".into())]);
        app.start_rename("Inkjet".into(), "Office".into(), None, sheet, &mut ctx);
        let enter = || {
            Event::Key(repriseapp::KeyInput {
                sym: reprisekit::textedit::keysym::RETURN,
                utf8: None,
                mods: repriseapp::Mods::default(),
                edit: None,
            })
        };

        let (ask, win) = question(&app).expect("Delete is up");
        assert!(matches!(ask, Ask::Delete(p) if p == "Laser"));
        assert_eq!(app.parent(win), Some(repriseapp::MAIN));
        sent();
        app.event(win, enter(), &mut ctx);
        assert!(
            matches!(&sent()[..], [Cmd::Delete(p)] if p == "Laser"),
            "Yes deletes Laser alone"
        );

        let (ask, win) = question(&app).expect("Rename is up after Delete's answer");
        assert!(matches!(ask, Ask::Rename { old, new, .. } if old == "Inkjet" && new == "Office"));
        assert_eq!(
            app.parent(win),
            Some(sheet),
            "Rename covers the sheet it came from"
        );
        app.event(win, enter(), &mut ctx);
        assert!(matches!(
            &sent()[..],
            [Cmd::Rename { old, new, device_uri: None }] if old == "Inkjet" && new == "Office"
        ));
        assert!(question(&app).is_none());
    }

    #[test]
    fn a_question_about_a_printer_that_is_gone_is_withdrawn() {
        let mut app = two_printers();
        worker_says(
            &mut app,
            [
                Msg::AskDelete("Laser".into()),
                Msg::AskDelete("Inkjet".into()),
            ],
        );
        let mut s = app.snapshot.clone();
        s.printers.retain(|p| p.name != "Laser");
        app.snapshot_in(s);
        let (ask, _) = question(&app).expect("Inkjet's question");
        assert!(matches!(ask, Ask::Delete(p) if p == "Inkjet"));
        assert_eq!(app.confirm.len(), 1);
    }

    #[test]
    fn a_second_delete_question_about_a_printer_already_asked_is_dropped() {
        let mut app = two_printers();
        let laser = || Msg::AskDelete("Laser".into());
        worker_says(
            &mut app,
            [laser(), laser(), Msg::AskDelete("Inkjet".into())],
        );
        let asked: Vec<&str> = (app.confirm.iter()).map(|(_, k)| k.printer()).collect();
        assert_eq!(asked, ["Laser", "Inkjet"]);
    }

    fn worker_says(app: &mut PrintersApp, msgs: impl IntoIterator<Item = Msg>) {
        let (tx, rx) = std::sync::mpsc::channel();
        for m in msgs {
            tx.send(m).unwrap();
        }
        app.rx = Some(rx);
        app.wake();
    }

    fn notice_over(app: &PrintersApp) -> Option<WinId> {
        app.parent(app.note.win()?)
    }

    #[test]
    fn a_notice_covers_its_printer_s_sheet_else_its_queue_else_the_main_window() {
        let mut app = two_printers();
        let laser_queue = app.open_queue("Laser").id();
        let laser_sheet = app.open_props("Laser", props::GENERAL).unwrap().id();
        let inkjet_queue = app.open_queue("Inkjet").id();
        let sent = |p: &str| Msg::TestPage(p.into());
        worker_says(&mut app, [sent("Laser"), sent("Inkjet"), sent("Office")]);
        assert_eq!(notice_over(&app), Some(laser_sheet), "Laser's sheet");
        app.note.close();
        assert_eq!(notice_over(&app), Some(inkjet_queue), "Inkjet's queue");
        app.note.close();
        assert_eq!(notice_over(&app), Some(MAIN), "no window of Office's");
        app.note.close();
        app.props.close(laser_sheet);
        worker_says(&mut app, [sent("Laser")]);
        assert_eq!(notice_over(&app), Some(laser_queue), "Laser's queue");
    }

    #[test]
    fn the_answer_to_an_add_goes_to_the_wizard_that_sent_it_or_else_to_a_box() {
        let finish = |app: &mut PrintersApp| {
            app.open_wizard();
            let service = avahi::announced("Lab", "_ipp._tcp", &[], 0);
            worker_says(
                app,
                [Msg::Network(avahi::device(&service).map(|d| vec![d]))],
            );
            let w = app.wizard.as_mut().unwrap();
            for _ in 0..2 {
                let next = reprisekit::controls::form::Event::Pressed(wizard::NEXT);
                w.event(next, &app.snapshot);
            }
            assert!(w.adding);
            w.id
        };
        let answer = |app: &mut PrintersApp, wizard: u64, result: cups::Result<()>| {
            let name = "Lab".to_string();
            let added = Msg::Added {
                wizard,
                name,
                result,
            };
            worker_says(app, [added]);
        };
        let refused = || Err(cups::Error::Refused("No such device.".into()));

        let mut app = two_printers();
        let closed = finish(&mut app);
        app.event(WIZARD, Event::CloseRequest, &mut test_ctx((512, 364)));
        assert!(app.wizard.is_none());
        answer(&mut app, closed, Err(cups::Error::Dismissed));
        assert!(
            !app.note.is_shown(),
            "a dismissed prompt has nothing to tell"
        );
        answer(&mut app, closed, refused());
        let shown = app.note.shown().expect("the failure is told");
        assert_eq!(shown.title, "Could not add the printer");
        assert_eq!(shown.fields.text, "No such device.");
        app.note.close();

        // It adds the same name.
        let open = finish(&mut app);
        answer(&mut app, closed, refused());
        assert!(app.note.is_shown());
        answer(&mut app, closed, Ok(()));
        assert!(app.wizard.as_ref().is_some_and(|w| w.adding));
        app.note.close();
        answer(&mut app, open, refused());
        assert!(app.wizard.as_ref().is_some_and(|w| !w.adding));
        assert!(!app.note.is_shown(), "its own page shows it");
        app.wizard = None;
        let open = finish(&mut app);
        answer(&mut app, open, Ok(()));
        assert!(app.wizard.is_none());
    }

    #[test]
    fn dropped_files_that_did_not_read_show_one_box_over_the_folder_that_takes_the_keyboard() {
        let mut app = two_printers();
        app.open_queue("Laser");
        app.event(MAIN, Event::Blink, &mut test_ctx(folder::CLIENT));
        app.warn_icon = Some(Canvas::new(32, 32));
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Msg::DropRefused {
            title: "Could not print drop".into(),
            body: "drop is not a regular file, and only files print.".into(),
        })
        .unwrap();
        app.rx = Some(rx);
        let r = app.wake();
        let boxes = app.children().into_iter().filter(|c| c.modal).count();
        assert_eq!(boxes, 1, "one box");
        let shown = app.note.shown().expect("the box is up");
        assert_eq!(shown.title, "Could not print drop");
        assert_eq!(
            shown.fields.text,
            "drop is not a regular file, and only files print."
        );
        assert!(shown.fields.icon.is_some(), "the warning icon");
        assert_eq!(notice_over(&app), Some(MAIN), "over the folder");
        assert!(r.raise.is_some(), "the box takes the keyboard");
        assert_eq!(r.raise, app.note.win(), "the box is the window raised");
    }

    #[test]
    fn a_long_notice_wraps_at_the_message_box_cap() {
        let ctx = test_ctx(props::CLIENT);
        let notice = |body: String| {
            let mut app = two_printers();
            let sheet = app.open_props("Laser", props::GENERAL).unwrap().id();
            let failed = Msg::Failed {
                title: "Rename".into(),
                body,
                printer: Some("Laser".into()),
            };
            worker_says(&mut app, [failed]);
            assert_eq!(notice_over(&app), Some(sheet));
            app.note.child(&ctx.text, &ctx.forms()).unwrap().size
        };
        let one_line = notice("Laser could not be paused.".into());
        let (w, h) = notice(format!(
            "Laser is now called Office, but Office could not be paused. {}",
            cups::Error::NeedsHelper.text()
        ));
        let cap = reprisekit::controls::msgbox::WRAP_W;
        assert!(w <= cap, "the notice wraps at {cap}, not {w}");
        assert!(h > one_line.1, "the notice takes more than one line");
    }

    #[test]
    fn a_test_page_sent_shows_the_information_icon_and_a_failure_the_warning_one() {
        let mut app = two_printers();
        app.warn_icon = Some(Canvas::new(32, 32));
        app.info_icon = Some(Canvas::new(16, 16));
        let icon_w = |app: &PrintersApp| {
            let shown = app.note.shown().expect("the box is up");
            shown.fields.icon.as_ref().map(|c| c.width)
        };
        worker_says(&mut app, [Msg::TestPage("Laser".into())]);
        assert_eq!(icon_w(&app), Some(16), "the information icon");
        app.note.close();
        let failed = Msg::Failed {
            title: "Pause Printer".into(),
            body: "Laser could not be paused.".into(),
            printer: Some("Laser".into()),
        };
        worker_says(&mut app, [failed]);
        assert_eq!(icon_w(&app), Some(32), "the warning icon");
    }

    #[test]
    fn a_notice_goes_with_the_window_it_covers() {
        let mut app = two_printers();
        let mut ctx = test_ctx(props::CLIENT);
        let sheet = app.open_props("Laser", props::GENERAL).unwrap().id();
        worker_says(&mut app, [Msg::TestPage("Laser".into())]);
        app.event(sheet, Event::CloseRequest, &mut ctx);
        assert!(!app.note.is_shown(), "closed with its sheet");

        app.open_props("Laser", props::GENERAL);
        let queue = app.open_queue("Inkjet").id();
        let sent = |p: &str| Msg::TestPage(p.into());
        worker_says(&mut app, [sent("Laser"), sent("Inkjet"), sent("Office")]);
        let mut s = app.snapshot.clone();
        s.printers.retain(|p| p.name != "Laser");
        app.snapshot_in(s);
        assert_eq!(
            app.note.boxes().count(),
            2,
            "Laser's notice left with its sheet"
        );
        assert_eq!(notice_over(&app), Some(queue), "Inkjet's notice is up");
        app.event(queue, Event::CloseRequest, &mut ctx);
        assert_eq!(
            app.note.boxes().count(),
            1,
            "Inkjet's notice left with its queue"
        );
        assert_eq!(notice_over(&app), Some(MAIN), "Office's notice stays");
    }

    #[test]
    fn a_sheet_is_owned_by_the_window_it_was_opened_from_and_leaves_with_it() {
        let mut app = two_printers();
        let mut ctx = test_ctx(queue::CLIENT);
        let laser_queue = app.open_queue("Laser").id();
        let inkjet_queue = app.open_queue("Inkjet").id();
        app.queue_outcome(laser_queue, queue::Outcome::Properties, &mut ctx);
        let laser = app.props.of("Laser").expect("Laser's sheet opened");
        app.folder_outcome(folder::Outcome::Properties("Inkjet".into()), &mut ctx);
        let inkjet = app.props.of("Inkjet").expect("Inkjet's sheet opened");
        assert_eq!(
            app.parent(laser),
            Some(laser_queue),
            "the queue window it opened from"
        );
        assert_eq!(app.parent(inkjet), Some(MAIN), "opened from the folder");
        assert_eq!(
            app.parent(laser_queue),
            Some(MAIN),
            "a queue window is the folder's"
        );

        app.folder_outcome(folder::Outcome::Properties("Laser".into()), &mut ctx);
        app.queue_outcome(inkjet_queue, queue::Outcome::Sharing, &mut ctx);
        assert_eq!(
            app.parent(laser),
            Some(laser_queue),
            "its queue window, raised from the folder"
        );
        assert_eq!(
            app.parent(inkjet),
            Some(MAIN),
            "the folder, raised from its queue"
        );

        worker_says(&mut app, [Msg::TestPage("Laser".into())]);
        assert_eq!(
            notice_over(&app),
            Some(laser),
            "the notice covers the sheet"
        );
        app.event(laser_queue, Event::CloseRequest, &mut ctx);
        assert_eq!(app.props.of("Laser"), None, "left with its queue window");
        assert!(!app.note.is_shown(), "the notice left with the sheet");
        app.event(inkjet_queue, Event::CloseRequest, &mut ctx);
        assert_eq!(app.props.of("Inkjet"), Some(inkjet), "the folder's stays");
    }

    #[test]
    fn a_rename_cupsd_did_not_make_leaves_its_windows_on_the_old_name() {
        let refused = Msg::Failed {
            title: "Could not rename the printer".into(),
            body: cups::Error::NotRunning.text(),
            printer: Some("Laser".into()),
        };
        let not_made = || Msg::Renamed {
            old: "Laser".into(),
            new: "Office".into(),
            made: false,
        };
        let down = Msg::Snapshot(Snapshot::default());
        let cases = [
            ("cupsd down", vec![not_made(), refused, down]),
            ("prompt dismissed", vec![not_made()]),
        ];
        for (case, replies) in cases {
            let mut app = two_printers();
            let mut ctx = test_ctx(props::CLIENT);
            let queue = app.open_queue("Laser").id();
            let sheet = app.open_props("Laser", props::GENERAL).unwrap().id();
            app.start_rename("Laser".into(), "Office".into(), None, sheet, &mut ctx);
            let told = replies.len() > 1;
            worker_says(&mut app, replies);
            if told {
                assert_eq!(notice_over(&app), Some(sheet), "{case}: over the sheet");
            }
            worker_says(&mut app, [Msg::Snapshot(two_printers().snapshot)]);
            assert_eq!(
                app.queues.get(queue).map(|q| q.printer.as_str()),
                Some("Laser"),
                "{case}: the queue window"
            );
            assert_eq!(
                app.props.get(sheet).map(|p| p.window_title()).as_deref(),
                Some("Laser Properties"),
                "{case}: the sheet"
            );
        }
    }

    #[test]
    fn a_deleted_printer_s_windows_close_and_the_other_printer_s_stay() {
        let mut app = two_printers();
        let laser = app.open_queue("Laser").id();
        app.open_props("Laser", props::GENERAL);
        let inkjet = app.open_queue("Inkjet").id();
        let mut s = app.snapshot.clone();
        s.printers.retain(|p| p.name != "Laser");
        app.snapshot_in(s);
        assert_eq!(app.queues.of("Laser"), None);
        assert_eq!(app.props.of("Laser"), None);
        assert_eq!(app.queues.of("Inkjet"), Some(inkjet));
        assert!(
            !app.refit_queues.contains(&laser),
            "the queue's fit goes with it"
        );
        assert!(app.refit_queues.contains(&inkjet));
    }
}
