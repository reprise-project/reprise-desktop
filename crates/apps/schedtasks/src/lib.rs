//! reprise-schedtasks: the systemd user manager's timers, and those New Task writes ([`units`]).
//! docs/programs.md covers what the window does.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("schedtasks");

mod datepick;
mod foldercopy;
mod model;
mod newtask;
mod notice;
mod output;
mod props;
mod runs;
mod systemd;
mod units;

use model::Task;
use repriseapp::asks::{self, Asks};
use repriseapp::cmdbar::{self, Bar};
use repriseapp::ctxmenu::{Popup, Step, item};
use repriseapp::detailslist::{List, Press};
use repriseapp::filedlg::{Driven, Host};
use repriseapp::oneshot::{self, MsgBox, NoticeBox};
use repriseapp::{App, BTN_RIGHT, Child, Ctx, Event, KeyInput, MAIN, PointerInput, Reply, WinId};
use reprisekit::access::{ROOT as ACCESS_ROOT, Tree};
use reprisekit::classic::widgets::BUTTON_H;
use reprisekit::controls::editmenu;
use reprisekit::controls::filedlg::{self, DlgMode, FileDlg};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::listview::{Column, Rows};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::msgbox::Fields;
use reprisekit::controls::propsheet;
use reprisekit::look::Paint;
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::keysym;
use reprisekit::tr;
use std::borrow::Cow;
use std::ffi::OsString;
use systemd::{Bus, Cmd, Update};

/// Wide enough for every column at its width, its scrollbar and its frame.
const CLIENT: (i32, i32) = (800, 400);
const MARGIN: i32 = 8;
const STATUS_Y: i32 = 40;
/// Between two buttons, and between two rows of them once they wrap.
const BUTTON_GAP: i32 = 6;
/// Where the list starts, at 100% text.
const LIST_Y: i32 = 60;

const PROPS: WinId = WinId::named("props");
const OUTPUT: WinId = WinId::named("output");
const NEW_TASK: WinId = WinId::named("new");
const BROWSE: WinId = WinId::named("browse");
const DATE: WinId = WinId::named("date");

#[derive(Debug, PartialEq, Eq)]
enum Picks {
    Program,
    /// The ready copy's folder, then where the copies of this one go.
    CopyFrom,
    CopyInto(std::path::PathBuf),
}

impl Picks {
    fn title(&self) -> String {
        match self {
            Picks::Program => tr!("browse-title"),
            Picks::CopyFrom => tr!("copy-from-title"),
            Picks::CopyInto(_) => tr!("copy-into-title"),
        }
    }
}

const RUN: &str = "run";
const STOP: &str = "stop";
const TOGGLE: &str = "toggle";
const PROPERTIES: &str = "properties";
const VIEW_OUTPUT: &str = "output";
const NEW: &str = "new";
const EDIT: &str = "edit";
const DELETE: &str = "delete";
const STATUS: &str = "status";

fn columns() -> [(String, i32); 5] {
    [
        (tr!("column-name"), 220),
        (tr!("column-schedule"), 220),
        (tr!("column-next"), 120),
        (tr!("column-last"), 120),
        (tr!("column-status"), 70),
    ]
}

#[derive(Default)]
struct Lines {
    cells: Vec<[String; 5]>,
    icon: Option<Canvas>,
}

impl Rows for Lines {
    fn len(&self) -> usize {
        self.cells.len()
    }
    fn icon(&self, _row: usize) -> Option<&Canvas> {
        self.icon.as_ref()
    }
    fn cell(&self, row: usize, col: usize) -> Cow<'_, str> {
        let cell = self.cells.get(row).and_then(|c| c.get(col));
        Cow::Borrowed(cell.map_or("", String::as_str))
    }
}

fn cells(t: &Task, is_12h: bool) -> [String; 5] {
    [
        t.name().to_string(),
        t.schedule(is_12h),
        t.next_text(is_12h),
        t.last_text(is_12h),
        t.status(),
    ]
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum SortKey {
    Time(Option<u64>),
    Text(String),
}

fn sort_key(t: &Task, col: usize, is_12h: bool) -> SortKey {
    match col {
        2 => SortKey::Time(t.next),
        3 => SortKey::Time(t.last),
        _ => SortKey::Text(cells(t, is_12h)[col].to_lowercase()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    New,
    Run,
    Stop,
    Toggle,
    Properties,
    Output,
    Edit,
    Delete,
}

/// A command's id is its index.
const BAR: [Act; 8] = [
    Act::New,
    Act::Run,
    Act::Stop,
    Act::Toggle,
    Act::Properties,
    Act::Output,
    Act::Edit,
    Act::Delete,
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct DeleteAsk(String);

struct SchedTasks {
    bus: Option<Bus>,
    tasks: Vec<Task>,
    /// The manager has listed the timers, once at least.
    listed: bool,
    unanswered: Option<String>,
    list: List<Lines>,
    /// The column a title click sorts by and whether it ascends; None keeps the manager's order.
    sort: Option<(usize, bool)>,
    form: Form,
    /// Stands in for the buttons where the look draws one ([`SchedTasks::adopt`]).
    cmdbar: Bar,
    glass: bool,
    popup: Option<Popup<Act>>,
    note: NoticeBox,
    props: Option<props::Props>,
    output: Option<output::Output>,
    new_task: Option<newtask::NewTaskBox>,
    browse: Option<FileDlg>,
    picks: Picks,
    date: Option<datepick::DatePick>,
    browse_host: Host,
    asking: Asks<DeleteAsk>,
    /// The timer New Task just made, picked once the list shows it.
    want_pick: Option<String>,
    /// The output that opens with the first list ([`notice::wanted`]).
    want_output: Option<output::Source>,
    big_icon: Option<Canvas>,
    warn_icon: Option<Canvas>,
    /// The icon scale the rows' icon, `big_icon` and `warn_icon` were fetched at.
    icons_scale: i32,
    is_12h: bool,
    configured: bool,
    /// How far the wrapped buttons push the status line and the list down, 100% px.
    drop: i32,
}

/// The buttons in their row's order.
const BUTTON_IDS: [&str; 8] = [
    RUN,
    STOP,
    TOGGLE,
    PROPERTIES,
    VIEW_OUTPUT,
    NEW,
    EDIT,
    DELETE,
];

fn buttons(bar: bool) -> Vec<Item> {
    let mut x = MARGIN;
    let mut items = Vec::new();
    let rows = [
        (RUN, tr!("run"), 85),
        (STOP, tr!("stop"), 75),
        (TOGGLE, tr!("disable"), 75),
        (PROPERTIES, tr!("properties"), 85),
        (VIEW_OUTPUT, tr!("view-output"), 90),
        (NEW, tr!("new-task"), 85),
        (EDIT, tr!("edit"), 75),
        (DELETE, tr!("delete"), 75),
    ];
    for (id, label, w) in rows.into_iter().filter(|_| !bar) {
        items.push(Item::button(
            id,
            Rect::new(x, MARGIN, w, BUTTON_H),
            &label,
            false,
            false,
        ));
        x += w + BUTTON_GAP;
    }
    items.push(Item::label(STATUS, Rect::new(MARGIN, STATUS_Y, 0, 13), ""));
    items
}

impl SchedTasks {
    fn new() -> SchedTasks {
        let columns = columns()
            .into_iter()
            .map(|(t, w)| Column::new(&t, w))
            .collect();
        let mut list = List::new(columns);
        list.view.frame = true;
        list.view.sorts = true;
        let mut form = Form::new(buttons(false));
        form.set_focus(None);
        SchedTasks {
            bus: None,
            tasks: Vec::new(),
            listed: false,
            unanswered: None,
            list,
            sort: None,
            form,
            cmdbar: Bar::default(),
            glass: false,
            popup: None,
            note: NoticeBox::default(),
            props: None,
            output: None,
            new_task: None,
            browse: None,
            date: None,
            picks: Picks::Program,
            browse_host: Host::default(),
            asking: Asks::default(),
            want_pick: None,
            want_output: None,
            big_icon: None,
            warn_icon: None,
            icons_scale: 0,
            is_12h: reprisefs::locale::is_12h(),
            configured: false,
            drop: 0,
        }
    }

    fn send(&self, cmd: Cmd) {
        if let Some(bus) = &self.bus {
            let _ = bus.cmds.send(cmd);
        }
    }

    fn picked(&self) -> Option<&Task> {
        self.list.selected().and_then(|i| self.tasks.get(i))
    }

    /// A run the manager forgot is unread until the worker's answer ([`Update::LastRun`]).
    fn show(&mut self, mut tasks: Vec<Task>) {
        for t in &mut tasks {
            let was = self.tasks.iter().find(|w| w.timer == t.timer);
            t.run_unread = t.run_forgotten() && was.is_none_or(|w| w.run_unread);
            if let Some(run) = was.and_then(Task::run) {
                t.keep_run(&run);
            }
        }
        let picked = self.picked().map(|t| t.timer.clone());
        self.tasks = tasks;
        self.sort_tasks();
        let made = self
            .want_pick
            .as_ref()
            .and_then(|w| self.tasks.iter().position(|t| t.timer == *w));
        if made.is_some() {
            self.want_pick = None;
        }
        let keep =
            made.or_else(|| picked.and_then(|p| self.tasks.iter().position(|t| t.timer == p)));
        self.list.view.selection = Default::default();
        self.list.view.selection.set_only(keep);
        if let Some(p) = &mut self.props {
            match self.tasks.iter().find(|t| t.timer == p.timer) {
                Some(t) => p.refresh(t, self.is_12h),
                None => self.props = None,
            }
        }
        self.sync();
        if let Some(source) = self.want_output.take() {
            // The journal still holds the runs of a task deleted since.
            let stem = source.service.strip_suffix(".service");
            let mut name = stem.unwrap_or(&source.service).to_string();
            if let Some(i) = (self.tasks.iter()).position(|t| t.service == source.service) {
                self.list.view.selection.set_only(Some(i));
                self.sync();
                name = self.tasks[i].name().to_string();
            }
            self.open_output(source, &name);
        }
    }

    fn open_output(&mut self, source: output::Source, name: &str) {
        self.send(Cmd::Output(source.clone()));
        self.output = Some(output::Output::new(source, name, self.is_12h));
    }

    fn sort_tasks(&mut self) {
        let Some((col, asc)) = self.sort else {
            return;
        };
        let is_12h = self.is_12h;
        let mut keyed: Vec<_> = std::mem::take(&mut self.tasks)
            .into_iter()
            .map(|t| (sort_key(&t, col, is_12h), t))
            .collect();
        keyed.sort_by(|a, b| if asc { a.0.cmp(&b.0) } else { b.0.cmp(&a.0) });
        self.tasks = keyed.into_iter().map(|(_, t)| t).collect();
    }

    fn sort_by(&mut self, col: usize) {
        let asc = !matches!(self.sort, Some((c, true)) if c == col);
        self.sort = Some((col, asc));
        self.list.view.sort = self.sort;
        let picked = self.picked().map(|t| t.timer.clone());
        self.sort_tasks();
        let keep = picked.and_then(|p| self.tasks.iter().position(|t| t.timer == p));
        self.list.view.selection = Default::default();
        self.list.view.selection.set_only(keep);
        self.sync();
    }

    fn sync(&mut self) {
        let is_12h = self.is_12h;
        self.list.view.rows.cells = self.tasks.iter().map(|t| cells(t, is_12h)).collect();
        let status = match &self.unanswered {
            Some(why) => tr!("status-unanswered", why = why.as_str()),
            None if !self.listed => String::new(),
            None if self.tasks.is_empty() => tr!("status-none"),
            None => tr!("status-count", count = self.tasks.len() as i64),
        };
        self.form.set_text(STATUS, &status);
        let picked = self.picked().cloned();
        self.form
            .set_enabled(RUN, picked.as_ref().is_some_and(Task::can_run));
        self.form
            .set_enabled(STOP, picked.as_ref().is_some_and(Task::running));
        self.form.set_enabled(VIEW_OUTPUT, picked.is_some());
        self.form.set_enabled(NEW, self.bus.is_some());
        self.form
            .set_enabled(EDIT, picked.as_ref().is_some_and(|t| t.ours));
        self.form
            .set_enabled(DELETE, picked.as_ref().is_some_and(|t| t.ours));
        self.form
            .set_enabled(TOGGLE, picked.as_ref().is_some_and(Task::can_toggle));
        self.form.set_enabled(PROPERTIES, picked.is_some());
        let label = match picked.as_ref().is_some_and(|t| !t.on()) {
            true => tr!("enable"),
            false => tr!("disable"),
        };
        // Every command keeps its place, so a double click never lands on the next one.
        let live = |act: Act| match act {
            Act::New => self.bus.is_some(),
            Act::Run => picked.as_ref().is_some_and(Task::can_run),
            Act::Stop => picked.as_ref().is_some_and(Task::running),
            Act::Toggle => picked.as_ref().is_some_and(Task::can_toggle),
            Act::Edit | Act::Delete => picked.as_ref().is_some_and(|t| t.ours),
            Act::Properties | Act::Output => picked.is_some(),
        };
        let commands = (BAR.iter().enumerate())
            .map(|(i, &act)| {
                let label = match act {
                    Act::New => tr!("new-task"),
                    Act::Run => tr!("run"),
                    Act::Stop => tr!("stop"),
                    Act::Toggle => label.clone(),
                    Act::Properties => tr!("properties"),
                    Act::Output => tr!("view-output"),
                    Act::Edit => tr!("edit"),
                    Act::Delete => tr!("delete"),
                };
                (label, i as u32, live(act))
            })
            .collect();
        self.cmdbar.set(commands);
        if let Some(Control::Button { label: l, .. }) =
            self.form.item_mut(TOGGLE).map(|i| &mut i.control)
        {
            *l = label;
        }
    }

    /// A look switch rebuilds the form.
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

    fn bar_layout(&self, ctx: &Ctx) -> reprisekit::controls::commandbar::Layout {
        let forms = ctx.forms();
        let r = Rect::new(0, 0, ctx.size.0, cmdbar::height(&forms));
        self.cmdbar.layout(r, &forms, &ctx.text)
    }

    fn bar_out(&mut self, out: cmdbar::Out, by_keyboard: bool, ctx: &Ctx) -> Reply {
        match out {
            cmdbar::Out::None | cmdbar::Out::Menu(..) => Reply::none(),
            cmdbar::Out::Redraw => Reply::redraw(),
            cmdbar::Out::Run(i) => BAR.get(i as usize).map_or(Reply::none(), |&a| self.act(a)),
            cmdbar::Out::More(under) => {
                let rows = (self.cmdbar.folded(&self.bar_layout(ctx)).into_iter())
                    .map(|(row, id)| (row, id.and_then(|i| BAR.get(i as usize).copied())))
                    .collect();
                self.popup = Popup::open(rows, under.x, under.bottom(), ctx, by_keyboard);
                if self.popup.is_none() {
                    self.cmdbar.menu_closed();
                }
                Reply::redraw()
            }
        }
    }

    /// At the first configure, a size kept from an earlier session grows to fit every column.
    fn widened(&mut self, ctx: &Ctx) -> Option<(i32, i32)> {
        if std::mem::replace(&mut self.configured, true) || ctx.maximized {
            return None;
        }
        let fit = ctx.forms().text.size(CLIENT).0;
        (ctx.size.0 < fit).then_some((fit, ctx.size.1))
    }

    /// The status line and the list move down under the last row of buttons.
    fn flow(&mut self, ctx: &Ctx) {
        let right = ctx.forms().text.within(ctx.size.0) - MARGIN;
        let (mut x, mut y) = (MARGIN, MARGIN);
        for id in BUTTON_IDS {
            let Some(it) = self.form.item_mut(id) else {
                continue;
            };
            let w = it.rect.width;
            if x > MARGIN && x + w > right {
                (x, y) = (MARGIN, y + BUTTON_H + BUTTON_GAP);
            }
            it.rect = Rect::new(x, y, w, BUTTON_H);
            x += w + BUTTON_GAP;
        }
        self.drop = y - MARGIN;
        if let Some(it) = self.form.item_mut(STATUS) {
            it.rect.y = STATUS_Y + self.drop;
            it.rect.width = (right - MARGIN).max(0);
        }
    }

    fn list_rect(&self, ctx: &Ctx) -> Rect {
        let y = ctx.forms().text.len(LIST_Y + self.drop);
        let (w, h) = ctx.size;
        Rect::new(MARGIN, y, (w - 2 * MARGIN).max(0), (h - y - MARGIN).max(0))
    }

    fn act(&mut self, act: Act) -> Reply {
        if act == Act::New {
            self.open_new();
            return Reply::redraw_all();
        }
        let Some(t) = self.picked().cloned() else {
            return Reply::none();
        };
        match act {
            Act::Run if t.can_run() => self.send(Cmd::Run(t.service)),
            Act::Stop if t.running() => self.send(Cmd::Stop(t.service)),
            Act::Toggle if t.can_toggle() => self.send(Cmd::Turn {
                on: !t.on(),
                timer: t.timer,
                file_state: t.file_state,
            }),
            Act::Properties => {
                self.props = Some(props::Props::new(&t, self.big_icon.clone(), self.is_12h));
                return Reply::redraw_all();
            }
            Act::Output => {
                self.open_output(output::Source::new(&t.service, ""), t.name());
                return Reply::redraw_all();
            }
            Act::Edit if t.ours => {
                self.open_edit(&t);
                return Reply::redraw_all();
            }
            Act::Delete if t.ours => {
                self.ask_delete(&t);
                return Reply::redraw_all();
            }
            _ => {}
        }
        Reply::redraw()
    }

    fn ask_delete(&mut self, t: &Task) {
        let b = MsgBox::new(
            tr!("delete-title"),
            Fields {
                text: tr!("delete-text", name = t.name(), unit = t.timer.as_str()),
                icon: self.warn_icon.clone(),
                buttons: vec![tr!("delete-yes"), tr!("delete-no")],
                default: 1,
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        )
        .sounding(repriseapp::sound::Event::Warning);
        self.asking.ask(b, DeleteAsk(t.timer.clone()));
    }

    fn open_edit(&mut self, t: &Task) {
        if self.new_task.is_none()
            && let Some(task) = self.read_task(t)
        {
            let b = newtask::NewTaskBox::edit(newtask::now, self.is_12h, &t.timer, &task, &task);
            self.new_task = Some(b.with_taken(self.names_but(&t.timer)));
        }
    }

    /// None once a box says the files no longer read as New Task wrote them.
    fn read_task(&mut self, t: &Task) -> Option<units::NewTask> {
        let task = std::path::Path::new(&t.file)
            .parent()
            .and_then(|dir| units::read(dir, &t.timer));
        if task.is_none() {
            let icon = self.warn_icon.clone();
            (self.note).show(&tr!("name"), tr!("edit-unread", name = t.name()), icon);
        }
        task
    }

    fn open_new(&mut self) {
        if self.new_task.is_none() {
            let b = newtask::NewTaskBox::new(newtask::now, self.is_12h);
            self.new_task = Some(b.with_taken(self.names_but("")));
        }
    }

    fn close_new(&mut self) {
        self.new_task = None;
        self.browse = None;
        self.date = None;
        self.note.withdraw(|w| w == NEW_TASK);
    }

    /// Opens the box behind the refused `cmd` again as it was filled. False for a command with
    /// nothing typed, and while another such box is open.
    fn reopen(&mut self, cmd: &Cmd) -> bool {
        if self.new_task.is_some() {
            return false;
        }
        let (now, is_12h) = (newtask::now, self.is_12h);
        let (b, own) = match cmd {
            Cmd::Create { task, .. } => (newtask::NewTaskBox::new(now, is_12h).filled(task), ""),
            Cmd::Edit { timer, was, task } => {
                let run_missed = task.run_missed;
                if *task
                    == (units::NewTask {
                        run_missed,
                        ..was.clone()
                    })
                {
                    // The check box of Properties.
                    return false;
                }
                (
                    newtask::NewTaskBox::edit(now, is_12h, timer, was, task),
                    &**timer,
                )
            }
            _ => return false,
        };
        self.new_task = Some(b.with_taken(self.names_but(own)));
        true
    }

    fn names_but(&self, own: &str) -> Vec<String> {
        (self.tasks.iter())
            .filter(|t| t.timer != own)
            .map(|t| t.name().to_string())
            .collect()
    }

    fn wake(&mut self) -> Reply {
        let updates: Vec<Update> = match &self.bus {
            Some(bus) => bus.updates.try_iter().collect(),
            None => Vec::new(),
        };
        let mut read_runs = false;
        for u in updates {
            match u {
                Update::Tasks(Ok(tasks)) => {
                    self.listed = true;
                    self.unanswered = None;
                    self.show(tasks);
                }
                Update::LastRun(timer, run) => {
                    if let Some(t) = self.tasks.iter_mut().find(|t| t.timer == timer) {
                        t.run_unread = false;
                        if let Some(run) = &run {
                            t.keep_run(run);
                        }
                        read_runs = true;
                    }
                }
                Update::Tasks(Err(why)) => {
                    self.unanswered = Some(why);
                    self.sync();
                }
                Update::Created(timer) => self.want_pick = Some(timer),
                Update::Output(source, read) => {
                    if let Some(o) = self.output.as_mut().filter(|o| o.source == source) {
                        o.show(read);
                    }
                }
                Update::Refused(cmd, why) => {
                    let typed = self.reopen(&cmd);
                    let text = match cmd {
                        Cmd::Run(unit) => tr!("refused-run", unit = unit, why = why),
                        Cmd::Stop(unit) => tr!("refused-stop", unit = unit, why = why),
                        Cmd::Turn {
                            timer, on: true, ..
                        } => {
                            tr!("refused-enable", unit = timer, why = why)
                        }
                        Cmd::Turn { timer, .. } => tr!("refused-disable", unit = timer, why = why),
                        Cmd::Create { .. } => tr!("refused-create", why = why),
                        Cmd::Edit { timer, .. } => tr!("refused-edit", unit = timer, why = why),
                        Cmd::Delete(timer) => tr!("refused-delete", unit = timer, why = why),
                        Cmd::Refresh | Cmd::Output(_) | Cmd::End => continue,
                    };
                    let (title, icon) = (tr!("name"), self.warn_icon.clone());
                    match typed {
                        true => self.note.show_over(NEW_TASK, &title, text, icon),
                        false => self.note.show(&title, text, icon),
                    }
                }
                Update::Returns(timer) => {
                    let task = self.tasks.iter().find(|t| t.timer == timer);
                    let name = task.map_or(&*timer, Task::name);
                    let text = tr!("disable-returns", name = name);
                    let icon = self.warn_icon.clone();
                    self.note.show(&tr!("name"), text, icon);
                }
                Update::Unloaded(timer, why) => {
                    let text = tr!("edit-unloaded", unit = timer, why = why);
                    let icon = self.warn_icon.clone();
                    self.note.show(&tr!("name"), text, icon);
                }
            }
        }
        // Once for all runs read by now, as a list sorted by them moves its rows.
        if read_runs {
            self.show(self.tasks.clone());
        }
        Reply::redraw_all()
    }

    fn open_menu(&mut self, x: i32, y: i32, ctx: &Ctx, by_keyboard: bool) -> Reply {
        let Some(t) = self.picked() else {
            return Reply::none();
        };
        let toggle = match t.on() {
            true => tr!("menu-disable"),
            false => tr!("menu-enable"),
        };
        let rows = vec![
            (item(&tr!("menu-run"), t.can_run()), Some(Act::Run)),
            (item(&tr!("menu-stop"), t.running()), Some(Act::Stop)),
            (item(&toggle, t.can_toggle()), Some(Act::Toggle)),
            (MenuItem::Separator, None),
            (item(&tr!("menu-output"), true), Some(Act::Output)),
            (item(&tr!("menu-edit"), t.ours), Some(Act::Edit)),
            (item(&tr!("menu-delete"), t.ours), Some(Act::Delete)),
            (MenuItem::Separator, None),
            (item(&tr!("menu-properties"), true), Some(Act::Properties)),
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
                    Some(a) => self.act(a),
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

    /// A button greyed under its own press parks the focus, which stays with the buttons.
    fn on_list(&self) -> bool {
        self.form.focus().is_none() && !self.form.parked() && !self.cmdbar.focused()
    }

    fn key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let r = self.list_rect(ctx);
        let on_list = self.on_list();
        Some(match k.sym {
            keysym::F5 => {
                self.send(Cmd::Refresh);
                Reply::none()
            }
            keysym::TAB | keysym::ISO_LEFT_TAB if !k.mods.ctrl && !k.mods.alt => {
                (self.form).tab_beside_list(k.sym == keysym::ISO_LEFT_TAB || k.mods.shift);
                Reply::redraw()
            }
            keysym::RETURN | keysym::KP_ENTER if on_list => self.act(Act::Properties),
            keysym::DELETE | keysym::KP_DELETE if on_list && k.mods == Default::default() => {
                self.act(Act::Delete)
            }
            sym if editmenu::opens(sym, k.mods.shift) => {
                let (x, y) = self.list.menu_anchor(&self.list.layout(r, ctx));
                self.open_menu(x, y, ctx, true)
            }
            _ if k.mods.alt || self.form.focus().is_some() || self.form.parked() => return None,
            _ => {
                let moved = self.list.key(k, r, ctx)?;
                self.sync();
                match moved {
                    true => Reply::redraw(),
                    false => Reply::none(),
                }
            }
        })
    }

    fn list_pointer(&mut self, ev: &PointerInput, ctx: &Ctx) -> Option<Reply> {
        let r = self.list_rect(ctx);
        let redraw = |b: bool| if b { Reply::redraw() } else { Reply::none() };
        Some(match *ev {
            PointerInput::Press {
                x, y, button, time, ..
            } if r.contains(x, y) => {
                self.form.set_focus(None);
                self.cmdbar.blur();
                let at = Click {
                    x,
                    y,
                    time,
                    double_ms: ctx.theme.metrics.double_click_ms,
                };
                let press = self.list.press(at, button, r, ctx);
                self.sync();
                match press {
                    Press::Activate(_) => self.act(Act::Properties),
                    Press::Row(_) if button == BTN_RIGHT => self.open_menu(x, y, ctx, false),
                    Press::None => Reply::none(),
                    _ => Reply::redraw(),
                }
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
            Event::CloseRequest => {
                return Reply {
                    quit: true,
                    ..Reply::none()
                };
            }
            Event::Resized => {
                let r = self.list_rect(ctx);
                self.list.follow(r, ctx);
                return Reply {
                    size: self.widened(ctx),
                    ..Reply::redraw()
                };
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
                    let released = self.list.follow_pointer(p, r, ctx);
                    if let Some(col) = released.column {
                        self.sort_by(col);
                    }
                    released.redraw
                }
                _ => false,
            };
        match repriseapp::keys::form_input(&mut self.form, &ev, ctx) {
            Some(form::Event::Pressed(RUN)) => self.act(Act::Run),
            Some(form::Event::Pressed(STOP)) => self.act(Act::Stop),
            Some(form::Event::Pressed(VIEW_OUTPUT)) => self.act(Act::Output),
            Some(form::Event::Pressed(EDIT)) => self.act(Act::Edit),
            Some(form::Event::Pressed(DELETE)) => self.act(Act::Delete),
            Some(form::Event::Pressed(NEW)) => self.act(Act::New),
            Some(form::Event::Pressed(TOGGLE)) => self.act(Act::Toggle),
            Some(form::Event::Pressed(PROPERTIES)) => self.act(Act::Properties),
            Some(form::Event::None) | None if !lit => Reply::none(),
            Some(_) | None => Reply::redraw(),
        }
    }

    fn props_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(p) = self.props.as_mut() else {
            return Reply::none();
        };
        let (closes, change) = match ev {
            Event::CloseRequest => (true, None),
            Event::Blink => {
                p.sheet.open_mut().blink(ctx.caret_on);
                return Reply::redraw();
            }
            ev => match repriseapp::keys::sheet_input(&mut p.sheet, &ev, ctx) {
                Some(propsheet::Event::None) | None => return Reply::none(),
                Some(e) => p.take(&e),
            },
        };
        if !closes && change.is_none() {
            return Reply::redraw();
        }
        let timer = p.timer.clone();
        if closes {
            self.props = None;
        }
        if let Some(run_missed) = change
            && let Some(t) = self.tasks.iter().find(|t| t.timer == timer).cloned()
        {
            let cmd = match self.read_task(&t) {
                Some(was) => {
                    let task = units::NewTask {
                        run_missed,
                        ..was.clone()
                    };
                    Cmd::Edit { timer, was, task }
                }
                // The read puts the check box back.
                None => Cmd::Refresh,
            };
            self.send(cmd);
        }
        Reply::redraw_all()
    }

    fn new_task_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.new_task.as_mut() else {
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => newtask::Outcome::Cancel,
            Event::Blink => {
                d.form.blink(ctx.caret_on);
                return Reply::redraw();
            }
            ev => match repriseapp::keys::form_input(&mut d.form, &ev, ctx) {
                Some(e) => d.event(e),
                None => return Reply::none(),
            },
        };
        match out {
            newtask::Outcome::None => Reply::none(),
            newtask::Outcome::Redraw => Reply::redraw(),
            newtask::Outcome::Browse => {
                let dir = d.browse_dir();
                self.browse_for(Picks::Program, dir, ctx)
            }
            newtask::Outcome::CopyFolder => self.browse_for(Picks::CopyFrom, newtask::home, ctx),
            newtask::Outcome::Calendar(date) => {
                let (y, mo, d, ..) = newtask::now();
                self.date = Some(datepick::DatePick::new(
                    date,
                    (y, mo, d),
                    reprisefs::locale::date_names(),
                    reprisefs::locale::first_weekday(),
                ));
                Reply::redraw_all()
            }
            newtask::Outcome::Create(task) => {
                match d.editing.clone() {
                    Some((timer, was)) => self.send(Cmd::Edit { timer, was, task }),
                    None => {
                        let taken = self.tasks.iter().map(|t| t.timer.clone()).collect();
                        self.send(Cmd::Create { task, taken });
                    }
                }
                self.close_new();
                Reply::redraw_all()
            }
            newtask::Outcome::Cancel => {
                self.close_new();
                Reply::redraw_all()
            }
        }
    }

    fn date_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.date.as_mut() else {
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => datepick::Outcome::Cancel,
            Event::Blink => {
                d.form.blink(ctx.caret_on);
                return Reply::redraw();
            }
            ev => match repriseapp::keys::form_input(&mut d.form, &ev, ctx) {
                Some(e) => d.event(e),
                None => return Reply::none(),
            },
        };
        match out {
            datepick::Outcome::None => return Reply::none(),
            datepick::Outcome::Redraw => return Reply::redraw(),
            datepick::Outcome::Picked(date) => {
                if let Some(n) = self.new_task.as_mut() {
                    n.dated(date);
                }
            }
            datepick::Outcome::Cancel => {}
        }
        self.date = None;
        Reply::redraw_all()
    }

    fn browse_for(
        &mut self,
        picks: Picks,
        dir: impl FnOnce() -> std::path::PathBuf + Send + 'static,
        ctx: &Ctx,
    ) -> Reply {
        let program = picks == Picks::Program;
        let fields = filedlg::Fields {
            title: picks.title(),
            accept_label: match program {
                true => tr!("browse-open"),
                false => tr!("copy-choose"),
            },
            mode: match program {
                true => DlgMode::Open,
                false => DlgMode::Folder,
            },
            multiple: false,
            filters: program.then(|| tr!("browse-all")).into_iter().collect(),
        };
        self.browse = Some(self.browse_host.open_last(dir, fields, ctx.forms().text));
        self.picks = picks;
        Reply::redraw_all()
    }

    fn browse_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(d) = &mut self.browse else {
            return Reply::none();
        };
        let (text, forms) = (ctx.text.clone(), ctx.forms());
        let picked = match self.browse_host.drive(d, &ev, &text, &forms, ctx) {
            Driven::Reply(r) => return *r,
            Driven::Cancelled => None,
            Driven::Picked(path) => Some(path),
        };
        self.browse = None;
        if let (Some(path), Some(n)) = (picked, self.new_task.as_mut()) {
            match std::mem::replace(&mut self.picks, Picks::Program) {
                Picks::Program => n.browsed(&path),
                Picks::CopyFrom => {
                    return self.browse_for(Picks::CopyInto(path), newtask::home, ctx);
                }
                Picks::CopyInto(from) => n.copies(&foldercopy::Job::new(&from, &path)),
            }
        }
        Reply::redraw_all()
    }

    fn question_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        let forms = ctx.forms();
        match self.asking.event(win, &ev, &ctx.text, &forms) {
            asks::Answer::None => Reply::none(),
            asks::Answer::Redraw => Reply::redraw(),
            asks::Answer::Closed(DeleteAsk(timer), Some(0)) => {
                if self.tasks.iter().any(|t| t.timer == timer && t.ours) {
                    self.send(Cmd::Delete(timer));
                }
                Reply::redraw_all()
            }
            asks::Answer::Closed(..) => Reply::redraw_all(),
        }
    }

    fn output_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(o) = self.output.as_mut() else {
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => output::Outcome::Close,
            Event::Blink => {
                o.form.blink(ctx.caret_on);
                return Reply::redraw();
            }
            ev => match repriseapp::keys::form_input(&mut o.form, &ev, ctx) {
                Some(e) => o.event(e),
                None => return Reply::none(),
            },
        };
        match out {
            output::Outcome::None => Reply::none(),
            output::Outcome::Redraw => Reply::redraw(),
            output::Outcome::Refresh => {
                let source = o.source.clone();
                self.send(Cmd::Output(source));
                Reply::redraw()
            }
            output::Outcome::Close => {
                self.output = None;
                Reply::redraw_all()
            }
        }
    }

    fn load_icons(&mut self, ctx: &mut Ctx) {
        if ctx.icon_scale_moved(&mut self.icons_scale) {
            self.list.view.rows.icon = ctx.icons.get(ICON, 16);
            self.big_icon = ctx.icons.get(ICON, 32);
            self.warn_icon = Some(ctx.box_icon(repriseapp::WARNING_ICON));
            self.browse_host.icons.prime(&mut ctx.icons);
        }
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
            self.cmdbar
                .draw(c, &ctx.text, &forms, &self.bar_layout(ctx));
        }
        self.list.draw(c, self.list_rect(ctx), ctx);
        if let Some(p) = &self.popup {
            p.draw(c, ctx);
        }
    }

    fn draw_new_task(&self, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
        if let Some(d) = &self.new_task {
            let paint = Paint {
                s: 1,
                ..forms.paint()
            };
            form::draw(c, &ctx.text, &paint, &d.form, true, forms.fonts.size_px);
        }
    }

    fn draw_date(&self, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
        if let Some(d) = &self.date {
            let paint = Paint {
                s: 1,
                ..forms.paint()
            };
            form::draw(c, &ctx.text, &paint, &d.form, true, forms.fonts.size_px);
        }
    }

    fn draw_browse(&self, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        if let Some(d) = &self.browse {
            let paint = Paint {
                s: 1,
                ..forms.paint()
            };
            let r = Rect::new(0, 0, d.client().0, d.client().1);
            d.draw(c, &ctx.text, &paint, r, forms.fonts.size_px);
        }
    }

    fn draw_output(&self, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
        if let Some(o) = &self.output {
            let paint = Paint {
                s: 1,
                ..forms.paint()
            };
            form::draw(c, &ctx.text, &paint, &o.form, true, forms.fonts.size_px);
        }
    }

    fn draw_props(&self, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
        if let Some(p) = &self.props {
            let paint = Paint {
                s: 1,
                ..forms.paint()
            };
            propsheet::draw(c, &ctx.text, &paint, &p.sheet, true, forms.fonts.size_px);
        }
    }
}

const ICON: &str = "appointment-soon";

impl App for SchedTasks {
    fn title(&self) -> String {
        tr!("name")
    }

    fn app_id(&self) -> String {
        "reprise.schedtasks".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        repriseapp::start_forms().text.size(CLIENT)
    }

    fn children(&self) -> Vec<Child> {
        let forms = repriseapp::start_forms();
        let text = repriseapp::start_text();
        let mut out = Vec::new();
        if let Some(p) = &self.props {
            out.push(Child {
                id: PROPS,
                title: p.title(),
                size: forms.text.size(props::CLIENT),
                fixed: true,
                modal: false,
            });
        }
        if let Some(d) = &self.new_task {
            out.push(Child {
                id: NEW_TASK,
                title: match d.editing {
                    Some(_) => tr!("edit-title"),
                    None => tr!("new-title"),
                },
                size: forms.text.size(newtask::CLIENT),
                fixed: true,
                modal: true,
            });
        }
        if let Some(d) = &self.browse {
            out.push(Child {
                id: BROWSE,
                title: self.picks.title(),
                size: d.client(),
                fixed: false,
                modal: true,
            });
        }
        if self.date.is_some() {
            out.push(Child {
                id: DATE,
                title: tr!("date-title"),
                size: forms.text.size(datepick::CLIENT),
                fixed: true,
                modal: true,
            });
        }
        out.extend(self.asking.child(&text, &forms));
        if let Some(o) = &self.output {
            out.push(Child {
                id: OUTPUT,
                title: o.title(),
                size: forms.text.size(output::CLIENT),
                fixed: true,
                modal: false,
            });
        }
        out.extend(self.note.child(&text, &forms));
        out
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.bus = Some(systemd::watch(waker));
        self.sync();
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.load_icons(ctx);
        self.adopt(&ctx.forms());
        let mut reply = match win {
            _ if matches!(ev, Event::Wake) => self.wake(),
            PROPS => return self.props_event(ev, ctx),
            OUTPUT => return self.output_event(ev, ctx),
            NEW_TASK => return self.new_task_event(ev, ctx),
            BROWSE => return self.browse_event(ev, ctx),
            DATE => return self.date_event(ev, ctx),
            w if self.asking.owns(w) => return self.question_event(w, ev, ctx),
            w if self.note.owns(w) => return self.note.event(w, &ev, &ctx.text, &ctx.forms()),
            _ => {
                self.flow(ctx);
                self.main_event(ev, ctx)
            }
        };
        reply.redraw |= self.list.hold_keys(self.on_list());
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        self.adopt(&forms);
        match win {
            PROPS => self.draw_props(c, ctx),
            OUTPUT => self.draw_output(c, ctx),
            NEW_TASK => self.draw_new_task(c, ctx),
            BROWSE => self.draw_browse(c, ctx),
            DATE => self.draw_date(c, ctx),
            w if self.asking.owns(w) => self.asking.draw(c, &forms, &ctx.text),
            w if self.note.owns(w) => self.note.draw(c, &forms, &ctx.text),
            _ => {
                self.flow(ctx);
                self.draw_main(c, ctx);
            }
        }
    }
}

impl repriseapp::Extended for SchedTasks {
    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
        match (win, &self.browse) {
            (MAIN, _) => Some((420, 200)),
            (BROWSE, Some(d)) => Some(d.min_client()),
            _ => None,
        }
    }

    /// Browse and the calendar box cover New Task; a question covers the window it was raised over.
    fn parent(&self, win: WinId) -> Option<WinId> {
        if self.note.owns(win) {
            return self.note.parent(win);
        }
        if self.asking.owns(win) {
            return self.asking.parent(win);
        }
        Some(match win {
            BROWSE | DATE if self.new_task.is_some() => NEW_TASK,
            _ => MAIN,
        })
    }

    fn drop_form(&mut self, win: WinId) -> Option<repriseapp::DropForm<'_>> {
        let form = match win {
            NEW_TASK => &mut self.new_task.as_mut()?.form,
            _ => return None,
        };
        Some(repriseapp::DropForm { form, px: None })
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<repriseapp::FileDrop<'_>> {
        (win == BROWSE).then_some(repriseapp::FileDrop {
            dlg: self.browse.as_mut()?,
            host: &mut self.browse_host,
        })
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win != MAIN {
            return repriseapp::reader_popup(self, win, ctx);
        }
        self.popup.as_ref()?;
        Some(Box::new(&mut self.popup))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        match win {
            PROPS => {
                if let Some(p) = &self.props {
                    oneshot::access_sheet(&p.sheet, tree, &ctx.text, forms.fonts.size_px);
                }
            }
            OUTPUT => {
                if let Some(o) = &self.output {
                    oneshot::access_form(&o.form, tree, &ctx.text, forms.fonts.size_px);
                }
            }
            NEW_TASK => {
                if let Some(d) = &self.new_task {
                    oneshot::access_form(&d.form, tree, &ctx.text, forms.fonts.size_px);
                }
            }
            DATE => {
                if let Some(d) = &self.date {
                    oneshot::access_form(&d.form, tree, &ctx.text, forms.fonts.size_px);
                }
            }
            BROWSE => {
                if let Some(d) = &self.browse {
                    let r = Rect::new(0, 0, d.client().0, d.client().1);
                    d.access(tree, r, &ctx.text, forms.fonts.size_px);
                }
            }
            w if self.asking.owns(w) => self.asking.access(tree, &ctx.text, &forms),
            w if self.note.owns(w) => self.note.access(tree, &ctx.text, &forms),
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
                    .access(&lay, tree, ACCESS_ROOT, "tasks", &tr!("list"));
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

pub fn main(args: Vec<OsString>) {
    let copy = foldercopy::Job::wanted(&args);
    // View Output shows a copy's log lines among those it prints for a person.
    reprisebus::journal::init_logger(match copy {
        Some(_) => "error",
        None => reprisebus::journal::PROGRAM_FILTER,
    });
    if let [flag, name] = args.as_slice()
        && flag == units::FAILED
    {
        return notice::tell(&name.to_string_lossy());
    }
    if let Some(job) = copy {
        job.run();
    }
    if args == [notice::FOLLOW] {
        return notice::follow();
    }
    if args == [units::AFTER_LOG_ON] {
        return units::wait_for_desktop();
    }
    if let [flag, dir, stem, boot] = args.as_slice()
        && flag == units::ONCE_PER_BOOT
    {
        let (stem, boot) = (stem.to_string_lossy(), boot.to_string_lossy());
        if let Err(e) = units::stamp_run(std::path::Path::new(dir), &stem, &boot) {
            log::error!("{stem} does not run, as its run was not stamped: {e}");
            std::process::exit(1);
        }
        return;
    }
    let mut app = SchedTasks::new();
    app.want_output = notice::wanted(&args);
    repriseapp::run(Box::new(app)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests;
