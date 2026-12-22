//! The Services page on [`TaskMgr`]: its list, the row menu, Start, Stop (asked first),
//! Restart, Start at Login and Open Log, and what the [`services`] threads post back.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};

use repriseapp::detailslist::List;
use repriseapp::oneshot::MsgBox;
use repriseapp::{Ctx, Event, Reply};
use reprisebus::services::{Failed, Manager, Reread, Verb};
use reprisekit::controls::listview::{self, Column};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::msgbox::Fields;
use reprisekit::raster::Rect;
use reprisekit::tr;

use crate::servicelog::{self, Log};
use crate::services::{self, Job, Msg, Post, Read, Service};
use crate::{Act, Ask, Page, Reach, TaskMgr};

pub struct Svc {
    pub list: List,
    /// Every row read, sorted; the list shows those at `shown`.
    pub rows: Vec<Service>,
    pub shown: Vec<usize>,
    /// The filter field's text and Show only failed ([`services::shows`]).
    pub filter: String,
    pub failed_only: bool,
    /// The columns shown, in order.
    pub cols: Vec<SvcCol>,
    /// The column sorted by, and whether ascending.
    pub sort: (SvcCol, bool),
    /// Show system services.
    pub system: bool,
    /// polkit may let this user start, stop and restart system services.
    pub manage_system: bool,
    /// The services a job is under way on.
    pub busy: HashSet<(Manager, String)>,
    pub reader: Option<Sender<Read>>,
    pub tx: Sender<Msg>,
    pub rx: Receiver<Msg>,
    /// A job off the event loop ([`services::run`]).
    pub run_job: fn(Job, Post),
    /// A log read off the event loop ([`services::read_log`]).
    pub read_log: fn(Manager, String, Post),
    /// Follows the user manager's changes ([`services::follow`]), from the page's first showing.
    pub follow: fn(Post),
    /// Where the threads post, once the window started.
    pub post: Option<Post>,
    pub following: bool,
    pub log: Option<Log>,
    /// The widths the user gave the columns (a divider drag, Size Column to Fit), but for the
    /// filler ([`Svc::filler`]).
    pub widths: HashMap<SvcCol, i32>,
    /// The widths [`Svc::fit`] last left, so one that differs is the user's.
    pub fitted: Vec<i32>,
}

impl Svc {
    pub fn new() -> Svc {
        let (tx, rx) = channel();
        let mut list = List::new(Vec::new());
        list.view.frame = true;
        list.view.sorts = true;
        list.view.reorder = true;
        list.view.full_row = true;
        let mut svc = Svc {
            list,
            rows: Vec::new(),
            shown: Vec::new(),
            filter: String::new(),
            failed_only: false,
            cols: SvcCol::ALL.to_vec(),
            sort: (SvcCol::Name, true),
            system: false,
            manage_system: true,
            busy: HashSet::new(),
            reader: None,
            tx,
            rx,
            run_job: services::run,
            read_log: services::read_log,
            follow: services::follow,
            post: None,
            following: false,
            log: None,
            widths: HashMap::new(),
            fitted: Vec::new(),
        };
        svc.show_columns();
        svc
    }

    fn cells(&self, s: &Service) -> Vec<String> {
        self.cols.iter().map(|c| c.text(s)).collect()
    }

    /// The list's columns from [`Svc::cols`]; the sort falls back to Name when its column goes.
    /// The rows take their cells at the next [`TaskMgr::show_services`].
    pub fn show_columns(&mut self) {
        if !self.cols.contains(&self.sort.0) {
            self.sort = (SvcCol::Name, true);
        }
        let v = &mut self.list.view;
        v.columns = (self.cols.iter())
            .map(|c| {
                let width = self.widths.get(c).copied().unwrap_or(c.width());
                Column::new(&c.title(), width)
            })
            .collect();
        let at = self.cols.iter().position(|&c| c == self.sort.0);
        v.sort = at.map(|i| (i, self.sort.1));
        self.fitted.clear();
    }

    /// Takes the widths the user changed since the last [`Svc::fit`]; true when there were any.
    pub fn note_widths(&mut self) -> bool {
        let (filler, _) = self.filler();
        let mut noted = false;
        let cols = self.cols.iter().zip(&self.list.view.columns);
        for (i, ((c, col), was)) in cols.zip(&self.fitted).enumerate() {
            if i != filler && col.width != *was {
                self.widths.insert(*c, col.width);
                noted = true;
            }
        }
        noted
    }

    /// The column that takes the room the others leave, by index, and its own width:
    /// Description, or Name while Description is hidden.
    pub fn filler(&self) -> (usize, i32) {
        let desc = self.cols.iter().position(|&c| c == SvcCol::Description);
        desc.map_or((0, SvcCol::Name.width()), |i| {
            (i, SvcCol::Description.width())
        })
    }

    /// Fits the columns to the list in `r`, which a wider window gives `room` past it: every
    /// column to at least its title (with the arrow while sorted), Status, Startup and Group to
    /// at least their widest value ([`SvcCol::values`]); Name to its widest cell, up to what
    /// leaves the filler ([`Svc::filler`]) its own width in `room`, unless the user sized Name;
    /// the filler then takes the rest of `r`, never under its own width, and widens toward its
    /// widest cell as far as `room` leaves.
    pub fn fit(&mut self, r: Rect, room: Rect, ctx: &Ctx) {
        let (i, own) = self.filler();
        self.note_widths();
        let name_sized = self.widths.contains_key(&SvcCol::Name);
        let (p, px, u) = (ctx.theme.paint(), ctx.theme.fonts.size_px, ctx.theme.text);
        let v = &self.list.view;
        let title = |k: usize| {
            let col = &v.columns[k];
            let plain = listview::title_width(&col.header_text(), &ctx.text, &p, px, u);
            let sorted = v.sort.is_some_and(|(s, _)| s == k);
            let arrow = sorted.then(|| listview::sorted_title_width(col, &ctx.text, &p, px, u));
            plain.max(arrow.unwrap_or(0))
        };
        let (own, name_floor) = (own.max(title(i)), SvcCol::Name.width().max(title(0)));
        (self.list.view).fit_titles(&ctx.text, &p, px, u);
        for (c, col) in self.cols.iter().zip(&mut self.list.view.columns) {
            let widest = (c.values().iter())
                .map(|v| listview::cell_width(v, &ctx.text, px, u))
                .max();
            col.width = col.width.max(widest.unwrap_or(0));
        }
        if i > 0 && !name_sized {
            self.list.view.columns[0].width = name_floor;
            self.list.fill(i, room, ctx);
            let max = name_floor + self.list.view.columns[i].width - own;
            (self.list.view).fit_cells(0, &ctx.text, px, u, max);
        }
        self.list.fill(i, room, ctx);
        let max = self.list.view.columns[i].width;
        self.list.fill(i, r, ctx);
        let fill = &mut self.list.view.columns[i];
        fill.width = fill.width.max(own);
        (self.list.view).fit_cells(i, &ctx.text, px, u, max);
        self.fitted = self.list.view.columns.iter().map(|c| c.width).collect();
    }
}

/// A Services column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SvcCol {
    Name,
    Description,
    Status,
    Startup,
    Group,
}

impl SvcCol {
    /// In table order, every one shown by default.
    pub const ALL: [SvcCol; 5] = [
        SvcCol::Name,
        SvcCol::Description,
        SvcCol::Status,
        SvcCol::Startup,
        SvcCol::Group,
    ];

    /// Its name in the state file.
    pub fn key(self) -> &'static str {
        match self {
            SvcCol::Name => "name",
            SvcCol::Description => "description",
            SvcCol::Status => "status",
            SvcCol::Startup => "startup",
            SvcCol::Group => "group",
        }
    }

    pub fn by_key(key: &str) -> Option<SvcCol> {
        SvcCol::ALL.into_iter().find(|c| c.key() == key)
    }

    pub fn title(self) -> String {
        match self {
            SvcCol::Name => tr!("col-svc-name"),
            SvcCol::Description => tr!("col-svc-description"),
            SvcCol::Status => tr!("column-status"),
            SvcCol::Startup => tr!("col-svc-startup"),
            SvcCol::Group => tr!("col-svc-group"),
        }
    }

    /// 100% px, the least while [`Svc::fit`] widens every column to its title, Name to its cells
    /// and Status, Startup and Group to their widest value; [`Svc::filler`] fills what the
    /// others leave.
    pub(crate) fn width(self) -> i32 {
        match self {
            SvcCol::Name => 150,
            SvcCol::Description => 190,
            SvcCol::Status => 70,
            SvcCol::Startup => 75,
            SvcCol::Group => 60,
        }
    }

    /// Every text a column of a fixed set of values shows, empty for the others.
    pub(crate) fn values(self) -> Vec<String> {
        match self {
            SvcCol::Status => services::Status::ALL.map(services::Status::text).to_vec(),
            SvcCol::Startup => services::Startup::ALL.map(services::Startup::text).to_vec(),
            SvcCol::Group => vec![
                services::group(Manager::User),
                services::group(Manager::System),
            ],
            SvcCol::Name | SvcCol::Description => Vec::new(),
        }
    }

    fn text(self, s: &Service) -> String {
        match self {
            SvcCol::Name => s.shown_name(),
            SvcCol::Description => s.description.clone(),
            SvcCol::Status => s.status.text(),
            SvcCol::Startup => s.startup.text(),
            SvcCol::Group => s.group(),
        }
    }
}

impl TaskMgr {
    fn post(&self, ctx: &Ctx) -> Post {
        Post {
            tx: self.svc.tx.clone(),
            wake: ctx.wake.clone(),
        }
    }

    /// Asks for the rows again, the unit files too when `files`.
    pub(crate) fn read_services(&self, files: bool) {
        if let Some(r) = &self.svc.reader {
            let _ = r.send(Read {
                system: self.svc.system,
                files,
            });
        }
    }

    pub(crate) fn selected_service(&self) -> Option<&Service> {
        let at = self.svc.list.selected().and_then(|i| self.svc.shown.get(i));
        at.and_then(|&i| self.svc.rows.get(i))
    }

    /// Whether `verb` may run on `s` now: its state takes it, no job is under way on it, and for a
    /// system service polkit may allow it.
    pub(crate) fn service_may(&self, s: &Service, verb: Verb) -> bool {
        let busy = (self.svc.busy).contains(&(s.manager, s.name.clone()));
        let allowed = s.manager == Manager::User || self.svc.manage_system;
        s.takes(verb) && !busy && allowed
    }

    pub(crate) fn take_services(&mut self, rows: Vec<Service>, manage_system: bool) {
        self.svc.manage_system = manage_system;
        let keep = self.selected_key();
        self.svc.rows = rows;
        self.show_services(keep);
    }

    fn selected_key(&self) -> Option<(Manager, String)> {
        (self.selected_service()).map(|s| (s.manager, s.name.clone()))
    }

    /// Sorts the rows and puts those the filter lets through in the list, `keep` selected.
    fn show_services(&mut self, keep: Option<(Manager, String)>) {
        let (col, ascending) = self.svc.sort;
        let text = |s: &Service| col.text(s).to_lowercase();
        let rows = &mut self.svc.rows;
        if ascending {
            rows.sort_by_cached_key(|s| (text(s), s.name.clone(), s.manager));
        } else {
            rows.sort_by_cached_key(|s| (Reverse(text(s)), s.name.clone(), s.manager));
        }
        let (filter, failed_only) = (self.svc.filter.as_str(), self.svc.failed_only);
        self.svc.shown = (0..rows.len())
            .filter(|&i| services::shows(&rows[i], filter, failed_only))
            .collect();
        let shown = || self.svc.shown.iter().map(|&i| &self.svc.rows[i]);
        self.svc.list.view.rows = shown()
            .map(|s| listview::Row {
                icon: None,
                cells: self.svc.cells(s),
            })
            .collect();
        let at = keep.and_then(|(m, n)| shown().position(|s| s.key() == (m, &n)));
        self.svc.list.view.selection.set_only(at);
        let n = self.svc.shown.len();
        self.svc.list.view.clamp_top(n.saturating_sub(1));
        // The filling column takes what is left beside the vertical bar, which comes and goes
        // with the rows.
        self.refit = true;
    }

    pub(crate) fn sort_services(&mut self, col: usize) {
        let Some(&c) = self.svc.cols.get(col) else {
            return;
        };
        let ascending = match self.svc.sort {
            (old, asc) if old == c => !asc,
            _ => true,
        };
        self.svc.sort = (c, ascending);
        self.svc.list.view.sort = Some((col, ascending));
        let keep = self.selected_key();
        self.show_services(keep);
        self.persist();
    }

    /// The Services columns after [`Svc::cols`] changed: the list's columns, then the rows' cells.
    pub(crate) fn show_svc_columns(&mut self) {
        self.svc.show_columns();
        let keep = self.selected_key();
        self.show_services(keep);
    }

    /// Shows the rows the filter field's `text` and Show only failed let through.
    pub(crate) fn filter_services(&mut self, text: &str, failed_only: bool) {
        self.svc.filter = text.to_string();
        self.svc.failed_only = failed_only;
        let keep = self.selected_key();
        self.show_services(keep);
    }

    pub(crate) fn set_system_services(&mut self, on: bool) {
        self.svc.system = on;
        if !on {
            let keep = self.selected_key();
            self.svc.rows.retain(|s| s.manager == Manager::User);
            self.show_services(keep);
        }
        self.read_services(true);
        self.persist();
    }

    /// The selected service's menu: the jobs, Start at Login for a user service, and Open Log.
    pub(crate) fn service_menu(&self) -> Option<Vec<(MenuItem, Option<Act>)>> {
        let s = self.selected_service()?;
        let asks_admin = self.asks_admin(Reach::Service(s.manager));
        let row = |label: String, verb: Verb| {
            let live = self.service_may(s, verb);
            (
                MenuItem::item(&label).enabled(live).shield(asks_admin),
                live.then_some(Act::Service(verb)),
            )
        };
        let mut rows = vec![
            row(tr!("menu-start"), Verb::Start),
            row(tr!("menu-stop"), Verb::Stop),
            row(tr!("menu-restart"), Verb::Restart),
        ];
        if s.manager == Manager::User {
            let on = s.startup == services::Startup::Automatic;
            let verb = if on { Verb::Disable } else { Verb::Enable };
            let live = self.service_may(s, verb);
            rows.push((MenuItem::Separator, None));
            rows.push((
                MenuItem::item(&tr!("menu-start-at-login"))
                    .checked(on)
                    .enabled(live),
                live.then_some(Act::Service(verb)),
            ));
        }
        rows.push((MenuItem::Separator, None));
        rows.push((MenuItem::item(&tr!("menu-open-log")), Some(Act::OpenLog)));
        Some(rows)
    }

    pub(crate) fn open_service_menu(
        &mut self,
        x: i32,
        y: i32,
        ctx: &Ctx,
        by_keyboard: bool,
    ) -> Reply {
        let Some(rows) = self.service_menu() else {
            return Reply::none();
        };
        self.popup = repriseapp::ctxmenu::Popup::open(rows, x, y, ctx, by_keyboard);
        Reply::redraw()
    }

    /// `verb` on the selected service: Stop asks first, the rest run at once.
    pub(crate) fn service_verb(&mut self, verb: Verb, ctx: &mut Ctx) -> Reply {
        let Some(s) = self
            .selected_service()
            .filter(|s| self.service_may(s, verb))
        else {
            return Reply::none();
        };
        let job = Job {
            manager: s.manager,
            name: s.name.clone(),
            verb,
        };
        if verb != Verb::Stop {
            self.run_service_job(job, ctx);
            return Reply::redraw();
        }
        let asks_admin = self.asks_admin(Reach::Service(job.manager));
        let b = MsgBox::new(
            tr!("warning-title"),
            Fields {
                text: tr!("stop-text", name = services::shown_name(&job.name)),
                icon: Some(ctx.box_icon(repriseapp::WARNING_ICON)),
                buttons: vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
                default: 1,
                max_w: repriseapp::dialog_max_w(),
                shield: [asks_admin, false, false],
                ..Default::default()
            },
        )
        .sounding(repriseapp::sound::Event::Warning);
        self.asks.ask(b, Ask::StopService(job));
        Reply::redraw()
    }

    pub(crate) fn run_service_job(&mut self, job: Job, ctx: &Ctx) {
        self.svc.busy.insert((job.manager, job.name.clone()));
        (self.svc.run_job)(job, self.post(ctx));
    }

    /// Open Log on the selected service; the window shows one service at a time, and one read
    /// of its log is under way at a time.
    pub(crate) fn open_log(&mut self, ctx: &Ctx) -> Reply {
        let Some(s) = self.selected_service() else {
            return Reply::none();
        };
        let (manager, name) = (s.manager, s.name.clone());
        let same = |l: &Log| l.manager == manager && l.name == name;
        if self.svc.log.as_ref().is_some_and(|l| same(l) && l.reading) {
            return Reply::redraw_all();
        }
        let is_12h = reprisefs::locale::is_12h();
        self.svc.log = Some(Log::new(manager, &name, is_12h));
        (self.svc.read_log)(manager, name, self.post(ctx));
        Reply::redraw_all()
    }

    /// Takes what the threads posted: rows, ended jobs (telling a failure), log lines and the
    /// manager's changes, which read the rows again while the page shows.
    pub(crate) fn service_msgs(&mut self, ctx: &mut Ctx) {
        let got: Vec<Msg> = self.svc.rx.try_iter().collect();
        let mut reread = None;
        for m in got {
            match m {
                Msg::Reread(r) => reread = reread.max(Some(r == Reread::Files)),
                // A read asked before the box last changed would bring back or hide rows.
                Msg::Listed { system, .. } if system != self.svc.system => {}
                Msg::Listed {
                    rows,
                    manage_system,
                    ..
                } => self.take_services(rows, manage_system),
                Msg::Done(job, r) => {
                    self.svc.busy.remove(&(job.manager, job.name.clone()));
                    if let Err(failed) = r
                        && let Some(text) = failed_text(&job, failed)
                    {
                        let icon = Some(ctx.box_icon(repriseapp::ERROR_ICON));
                        self.errors.show(&tr!("title"), text, icon);
                    }
                    self.read_services(true);
                }
                Msg::Log {
                    manager,
                    name,
                    read,
                } => {
                    if let Some(l) =
                        (self.svc.log.as_mut()).filter(|l| l.manager == manager && l.name == name)
                    {
                        l.show(read);
                    }
                }
            }
        }
        if let Some(files) = reread
            && self.page() == Page::Services
        {
            self.read_services(files);
        }
    }

    pub(crate) fn log_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(l) = self.svc.log.as_mut() else {
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => servicelog::Outcome::Close,
            Event::Blink => {
                l.form.blink(ctx.caret_on);
                return Reply::redraw();
            }
            ev => match repriseapp::keys::form_input(&mut l.form, &ev, ctx) {
                Some(e) => l.event(e),
                None => return Reply::none(),
            },
        };
        match out {
            servicelog::Outcome::None => Reply::none(),
            servicelog::Outcome::Redraw => Reply::redraw(),
            servicelog::Outcome::Refresh => {
                let (manager, name) = (l.manager, l.name.clone());
                (self.svc.read_log)(manager, name, self.post(ctx));
                Reply::redraw()
            }
            servicelog::Outcome::Close => {
                self.svc.log = None;
                Reply::redraw_all()
            }
        }
    }

    /// The Services page opened: its rows are read afresh, and the manager's changes followed
    /// from now on.
    pub(crate) fn services_shown(&mut self) {
        if self.page() != Page::Services {
            return;
        }
        if !self.svc.following
            && let Some(post) = self.svc.post.clone()
        {
            self.svc.following = true;
            (self.svc.follow)(post);
        }
        self.read_services(true);
    }
}

/// What a box says when `job` failed; nothing for a dismissed password prompt.
fn failed_text(job: &Job, failed: Failed) -> Option<String> {
    let name = services::shown_name(&job.name);
    let name = name.as_str();
    let why = match failed {
        Failed::Dismissed => return None,
        Failed::Unchanged if job.verb == Verb::Disable => {
            return Some(tr!("disable-unchanged", name = name));
        }
        Failed::Unchanged => return Some(tr!("enable-unchanged", name = name)),
        Failed::NotSent => tr!("job-not-sent"),
        Failed::Told(told) => reprisebus::told_text!(told),
    };
    Some(match job.verb {
        Verb::Start => tr!("start-failed", name = name, why = why),
        Verb::Stop => tr!("stop-failed", name = name, why = why),
        Verb::Restart => tr!("restart-failed", name = name, why = why),
        Verb::Enable => tr!("enable-failed", name = name, why = why),
        Verb::Disable => tr!("disable-failed", name = name, why = why),
    })
}
