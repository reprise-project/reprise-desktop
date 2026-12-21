//! Printers: a task pane beside a Details list of the CUPS printers, or under Glass the shell
//! layout ([`shell`]), in client coordinates.

use repriseapp::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Ctx, KeyInput};
use reprisekit::access::{ROOT, Tree};
use reprisekit::art::printbadge::{self, Badge};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::listview::{self, Column, IconRows};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::taskpane::{self, Body, Section, TaskPane};
use reprisekit::look::Paint;
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::keysym;
use reprisekit::tr;

use crate::cups::{self, Printer, PrinterState, Snapshot};
use repriseapp::ctxmenu::{Popup, Step, item};
use repriseapp::detailslist::{List, Press};
use repriseapp::print::cups::{NoTarget, target};
use repriseapp::print::login_name;
use repriseapp::scan::Device;
use std::ffi::OsString;

mod shell;
pub use shell::{ME, Part};

pub const CLIENT: (i32, i32) = (900, 480);

const PANE_W: i32 = 200;
const LIST_X: i32 = 210;
const LIST_Y: i32 = 1;

const NAME_W: i32 = 170;
const DOCS_W: i32 = 84;
const STATUS_W: i32 = 130;
const COMMENT_W: i32 = 110;
const LOCATION_W: i32 = 100;
const MODEL_W: i32 = CLIENT.0 - LIST_X - (NAME_W + DOCS_W + STATUS_W + COMMENT_W + LOCATION_W);

const TASKS: usize = 0;
const DETAILS: usize = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Add,
    Refresh,
    Open(String),
    SetDefault(String),
    Pause(String),
    Resume(String),
    CancelAll(String),
    Sharing(String),
    Properties(String),
    /// Scanner `name`'s Properties, by its device name.
    Scanner(String),
    Delete(String),
    Rename {
        old: String,
        new: String,
    },
    BadName(String),
    Spawn(Vec<OsString>),
    /// Text typed into the address that names nothing ([`panel::unknown`](repriseapp::navrow::panel::unknown)).
    NotFound(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Act {
    Out(Outcome),
    Rename,
}

fn badges(p: &Printer, default: bool) -> Vec<Badge> {
    let mut b = Vec::new();
    if default {
        b.push(Badge::Default);
    }
    if p.state == PrinterState::Stopped {
        b.push(if p.paused() {
            Badge::Paused
        } else {
            Badge::Error
        });
    }
    b
}

pub fn cells(p: &Printer, s: &Snapshot) -> Vec<String> {
    let docs = s.documents_of(&p.name).count();
    vec![
        p.name.clone(),
        docs.to_string(),
        p.status_word(),
        p.info.clone(),
        p.location.clone(),
        p.make_model.clone(),
    ]
}

fn actions(p: &Printer, s: &Snapshot, menu: bool) -> Vec<(String, bool, Option<Act>)> {
    let name = &p.name;
    let out = |o: Outcome| Some(Act::Out(o));
    let is_default = s.default.as_deref() == Some(name.as_str());
    let jobs = s.documents_of(name).next().is_some();
    let stopped = p.state == PrinterState::Stopped;
    let mut rows = Vec::new();
    if menu {
        rows.push((tr!("folder-open"), true, out(Outcome::Open(name.clone()))));
        rows.push((String::new(), false, None));
        rows.push((
            tr!("folder-set-default"),
            !is_default,
            out(Outcome::SetDefault(name.clone())),
        ));
        rows.push(if stopped {
            (
                tr!("folder-resume"),
                true,
                out(Outcome::Resume(name.clone())),
            )
        } else {
            (tr!("folder-pause"), true, out(Outcome::Pause(name.clone())))
        });
        rows.push((
            tr!("folder-cancel-all"),
            jobs,
            out(Outcome::CancelAll(name.clone())),
        ));
        rows.push((
            tr!("folder-sharing"),
            true,
            out(Outcome::Sharing(name.clone())),
        ));
        rows.push((String::new(), false, None));
        rows.push((
            tr!("folder-delete"),
            true,
            out(Outcome::Delete(name.clone())),
        ));
        rows.push((tr!("folder-rename"), true, Some(Act::Rename)));
        rows.push((String::new(), false, None));
        rows.push((
            tr!("folder-properties"),
            true,
            out(Outcome::Properties(name.clone())),
        ));
        return rows;
    }
    rows.push((
        tr!("folder-task-open"),
        true,
        out(Outcome::Open(name.clone())),
    ));
    if !is_default {
        rows.push((
            tr!("folder-task-set-default"),
            true,
            out(Outcome::SetDefault(name.clone())),
        ));
    }
    rows.push(if stopped {
        (
            tr!("folder-task-resume"),
            true,
            out(Outcome::Resume(name.clone())),
        )
    } else {
        (
            tr!("folder-task-pause"),
            true,
            out(Outcome::Pause(name.clone())),
        )
    });
    rows.push((
        tr!("folder-task-cancel-all"),
        jobs,
        out(Outcome::CancelAll(name.clone())),
    ));
    rows.push((
        tr!("folder-task-share"),
        true,
        out(Outcome::Sharing(name.clone())),
    ));
    rows.push((tr!("folder-task-rename"), true, Some(Act::Rename)));
    rows.push((
        tr!("folder-task-delete"),
        true,
        out(Outcome::Delete(name.clone())),
    ));
    rows.push((
        tr!("folder-task-properties"),
        true,
        out(Outcome::Properties(name.clone())),
    ));
    rows
}

/// Whether `act` asks for an administrator's password under `prompts`.
fn asks_admin(act: &Option<Act>, prompts: cups::Prompts) -> bool {
    match act {
        Some(Act::Out(
            Outcome::Add | Outcome::Delete(_) | Outcome::Pause(_) | Outcome::Resume(_),
        ))
        | Some(Act::Rename) => prompts.any,
        Some(Act::Out(Outcome::SetDefault(_))) => prompts.set_default,
        Some(Act::Out(Outcome::CancelAll(_))) => prompts.cancel_all,
        _ => false,
    }
}

/// A scanner's row: its label, its kind under Comments and its model.
fn scanner_cells(d: &Device, label: &str) -> Vec<String> {
    vec![
        label.to_string(),
        String::new(),
        String::new(),
        d.kind.clone(),
        String::new(),
        d.model.clone(),
    ]
}

/// A fact about a scanner, as SANE gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScannerFact {
    Maker,
    Model,
    Kind,
    Device,
}

/// The facts SANE gives for `d`, empty ones left out.
pub(crate) fn scanner_facts(d: &Device) -> Vec<(ScannerFact, &str)> {
    [
        (ScannerFact::Maker, d.maker()),
        (ScannerFact::Model, d.model.trim()),
        (ScannerFact::Kind, d.kind.trim()),
        (ScannerFact::Device, d.name.as_str()),
    ]
    .into_iter()
    .filter(|(_, v)| !v.is_empty())
    .collect()
}

/// The details pane's lines and the Properties box's text for a scanner.
pub fn scanner_details(d: &Device) -> Vec<String> {
    (scanner_facts(d).into_iter())
        .map(|(f, value)| match f {
            ScannerFact::Maker => tr!("folder-scanner-maker", value = value),
            ScannerFact::Model => tr!("folder-scanner-model", value = value),
            ScannerFact::Kind => tr!("folder-scanner-kind", value = value),
            ScannerFact::Device => tr!("folder-scanner-device", value = value),
        })
        .collect()
}

fn details(p: Option<&Printer>, s: &Snapshot) -> Vec<(String, bool)> {
    if !s.running {
        return vec![
            (tr!("folder-cups-not-running"), true),
            (String::new(), false),
            (tr!("folder-cups-install"), false),
        ];
    }
    match p {
        Some(p) => {
            let docs = s.documents_of(&p.name).count();
            let mut l = vec![(p.name.clone(), true)];
            if s.default.as_deref() == Some(p.name.as_str()) {
                l.push((tr!("folder-default-printer"), false));
            }
            l.push((tr!("folder-detail-status", status = p.status_word()), false));
            l.push((
                tr!("folder-detail-documents", count = docs.to_string()),
                false,
            ));
            if !p.make_model.is_empty() {
                l.push((
                    tr!("folder-detail-model", model = p.make_model.as_str()),
                    false,
                ));
            }
            if !p.location.is_empty() {
                l.push((
                    tr!("folder-detail-location", location = p.location.as_str()),
                    false,
                ));
            }
            l
        }
        None if s.printers.is_empty() => vec![
            (tr!("folder-printers"), true),
            (String::new(), false),
            (tr!("folder-no-printers"), false),
        ],
        None => vec![
            (tr!("folder-printers"), true),
            (tr!("folder-system-folder"), false),
        ],
    }
}

/// A name a printer can take: spaces turn into underscores (cupsd takes
/// none), and the characters it refuses are refused. `Ok(None)` for an
/// empty or unchanged name, which renames nothing.
pub fn check_name(old: &str, typed: &str, s: &Snapshot) -> Result<Option<String>, String> {
    let name = typed.trim().replace(' ', "_");
    if name.is_empty() || name == old {
        return Ok(None);
    }
    if name.len() > 127 {
        return Err(tr!("folder-name-too-long"));
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '/' | '\\' | '#' | '?' | '\'' | '"' | '@'))
    {
        return Err(tr!("folder-name-characters"));
    }
    match cups::name_clash(old, &name, s) {
        Some(why) => Err(why),
        None => Ok(Some(name)),
    }
}

pub struct Folder {
    pub pane: TaskPane,
    pub list: List<IconRows>,
    /// The printers shown: under the shell layout, those the search keeps of `all_names`.
    names: Vec<String>,
    all_names: Vec<String>,
    all_cells: Vec<listview::Row>,
    default: Option<String>,
    /// Why a drop on the list's empty space has no printer to print on ([`Folder::drop_target`]).
    drop_nowhere: Option<NoTarget>,
    popup: Option<Popup<Act>>,
    tasks: Vec<Option<Act>>,
    /// The printer an open menu acts on: a refresh that drops it closes the menu.
    popup_for: Option<String>,
    running: bool,
    /// Which tasks ask for an administrator's password, and wear the shield.
    prompts: cups::Prompts,
    /// The login name, whose own documents cancel without a password.
    user: String,
    pub shell: shell::Shell,
    /// The printer icon at [`reprisekit::controls::detailspane::ICON`] px, for the details pane.
    pub folder_icon: Option<Canvas>,
    /// The scanners SANE found, and those the search keeps, listed after the printers.
    scanners: Vec<Device>,
    shown_scanners: Vec<Device>,
    /// Each of `scanners`' [`repriseapp::scan::labels`].
    scanner_labels: Vec<String>,
    /// The scanners' row icon, at the printers' size.
    pub scanner_icon: Option<Canvas>,
    /// A scanner at [`reprisekit::controls::detailspane::ICON`] px, for the details pane.
    pub scanner_pane_icon: Option<Canvas>,
}

impl Default for Folder {
    fn default() -> Folder {
        Folder::new()
    }
}

impl Folder {
    /// The open context menu, for the host's popups.
    pub fn popup(&mut self) -> Box<dyn Hosted + '_> {
        Box::new(&mut self.popup)
    }

    pub fn new() -> Folder {
        let mut shell = shell::Shell::default();
        repriseapp::navrow::panel::set_place(&mut shell.nav, ME);
        Folder {
            pane: TaskPane {
                sections: vec![
                    Section::links(tr!("folder-tasks"), Vec::new()),
                    Section::lines(tr!("folder-details"), Vec::new()),
                ],
                ..Default::default()
            },
            list: List::new(vec![
                Column::new(&tr!("folder-column-name"), NAME_W),
                Column::new(&tr!("folder-column-documents"), DOCS_W),
                Column::new(&tr!("folder-column-status"), STATUS_W),
                Column::new(&tr!("folder-column-comments"), COMMENT_W),
                Column::new(&tr!("folder-column-location"), LOCATION_W),
                Column::new(&tr!("folder-column-model"), MODEL_W),
            ]),
            names: Vec::new(),
            all_names: Vec::new(),
            all_cells: Vec::new(),
            default: None,
            drop_nowhere: None,
            popup: None,
            tasks: Vec::new(),
            popup_for: None,
            running: false,
            prompts: cups::Prompts::default(),
            user: login_name(),
            shell,
            folder_icon: None,
            scanners: Vec::new(),
            shown_scanners: Vec::new(),
            scanner_labels: Vec::new(),
            scanner_icon: None,
            scanner_pane_icon: None,
        }
    }

    pub fn refresh(&mut self, s: &Snapshot, icon: Option<&Canvas>) {
        if let Some(name) = &self.popup_for
            && s.printer(name).is_none()
        {
            self.popup = None;
            self.menus_closed();
        }
        self.all_names = s.printers.iter().map(|p| p.name.clone()).collect();
        self.default = s.default.clone();
        self.all_cells = s
            .printers
            .iter()
            .map(|p| {
                let is_default = s.default.as_deref() == Some(p.name.as_str());
                listview::Row {
                    icon: icon
                        .map(|i| std::rc::Rc::new(printbadge::apply(i, &badges(p, is_default)))),
                    cells: cells(p, s),
                }
            })
            .collect();
        self.filter(s);
    }

    pub fn selected_name(&self) -> Option<&str> {
        self.list
            .selected()
            .and_then(|i| self.names.get(i))
            .map(String::as_str)
    }

    fn selected<'a>(&self, s: &'a Snapshot) -> Option<&'a Printer> {
        s.printer(self.selected_name()?)
    }

    /// The scanners SANE found, listed after the printers.
    pub fn set_scanners(&mut self, scanners: Vec<Device>, s: &Snapshot) {
        self.scanner_labels = repriseapp::scan::labels(&scanners);
        self.scanners = scanners;
        self.filter(s);
    }

    pub fn scanner(&self, name: &str) -> Option<&Device> {
        self.scanners.iter().find(|d| d.name == name)
    }

    /// The name scanner `d` is listed under, told apart from another of its model.
    pub fn scanner_label(&self, d: &Device) -> String {
        (self.scanners.iter().position(|o| o.name == d.name))
            .and_then(|i| self.scanner_labels.get(i).cloned())
            .unwrap_or_else(|| d.label())
    }

    fn selected_scanner(&self) -> Option<&Device> {
        self.scanner_at(self.list.selected()?)
    }

    /// The scanner on row `row`, which follows the printers'.
    fn scanner_at(&self, row: usize) -> Option<&Device> {
        self.shown_scanners.get(row.checked_sub(self.names.len())?)
    }

    pub fn select_name(&mut self, name: &str, ctx: &Ctx, s: &Snapshot) {
        let i = self.names.iter().position(|n| n == name);
        let (_, r) = self.layout(ctx);
        self.list.select(i, r, ctx);
        self.set_pane(s);
    }

    /// Shields the tasks, commands and menu rows that `prompts` says ask for an administrator.
    pub fn shield(&mut self, prompts: cups::Prompts, s: &Snapshot) {
        self.prompts = prompts;
        self.set_pane(s);
    }

    /// The prompts of printer `name`, whose documents say whether cancelling them all asks.
    fn prompts_for(&self, name: &str, s: &Snapshot) -> cups::Prompts {
        self.prompts.for_queue(s.documents_of(name), &self.user)
    }

    fn set_pane(&mut self, s: &Snapshot) {
        let mut rows = vec![taskpane::Row {
            icon: None,
            text: tr!("folder-task-add"),
            enabled: s.running,
            shield: self.prompts.any,
        }];
        let mut acts = vec![Some(Act::Out(Outcome::Add))];
        let scanner = self.selected_scanner().cloned();
        if let Some(d) = &scanner {
            rows.push(taskpane::Row {
                icon: None,
                text: tr!("folder-task-scanner-properties"),
                enabled: true,
                shield: false,
            });
            acts.push(Some(Act::Out(Outcome::Scanner(d.name.clone()))));
        }
        if let Some(p) = self.selected(s) {
            let prompts = self.prompts_for(&p.name, s);
            for (text, enabled, act) in actions(p, s, false) {
                rows.push(taskpane::Row {
                    icon: None,
                    text,
                    enabled,
                    shield: asks_admin(&act, prompts),
                });
                acts.push(act);
            }
        }
        self.tasks = acts;
        self.pane.sections[TASKS].body = Body::Links(rows);
        self.pane.sections[DETAILS].body = Body::Lines(match &scanner {
            Some(d) => [(self.scanner_label(d), true)]
                .into_iter()
                .chain(scanner_details(d).into_iter().map(|l| (l, false)))
                .collect(),
            None => details(self.selected(s), s),
        });
        self.pane.hot = None;
        self.pane.settle_focus();
        self.running = s.running;
        self.sync_shell(s);
    }

    /// The task pane and the list, the pane widening with the text.
    pub fn layout(&self, ctx: &Ctx) -> (Rect, Rect) {
        if let Some(sl) = self.shell_layout(ctx) {
            return (Rect::new(0, 0, 0, 0), sl.list);
        }
        let (w, h) = ctx.size;
        let (pane_w, list_x) = (ctx.theme.text.len(PANE_W), ctx.theme.text.len(LIST_X));
        (
            Rect::new(0, 0, pane_w, h),
            Rect::new(list_x, LIST_Y, (w - list_x).max(1), (h - LIST_Y).max(1)),
        )
    }

    pub fn fit_columns(&mut self, ctx: &Ctx) {
        let (_, r) = self.layout(ctx);
        self.list.fit_last(r, ctx);
        self.list.follow(r, ctx);
    }

    fn pane_layout(&self, ctx: &Ctx) -> taskpane::Layout {
        let (pane_r, _) = self.layout(ctx);
        taskpane::layout(
            &self.pane,
            &ctx.text,
            ctx.theme.fonts.size_px,
            pane_r,
            &ctx.theme.controls(),
        )
    }

    pub fn begin_rename(&mut self) -> Outcome {
        let Some(i) = self.list.selected() else {
            return Outcome::None;
        };
        let Some(name) = self.names.get(i) else {
            return Outcome::None;
        };
        let name = name.clone();
        self.pane.focus = None;
        self.list.begin_rename(i, &name);
        Outcome::Redraw
    }

    fn commit_rename(&mut self, s: &Snapshot) -> Outcome {
        let Some((i, ed)) = self.list.view.edit.take() else {
            return Outcome::None;
        };
        let Some(old) = self.names.get(i).cloned() else {
            return Outcome::Redraw;
        };
        match check_name(&old, ed.text(), s) {
            Ok(None) => Outcome::Redraw,
            Ok(Some(new)) => Outcome::Rename { old, new },
            Err(why) => Outcome::BadName(why),
        }
    }

    fn popup_step(&mut self, step: Step<Act>) -> Outcome {
        match step {
            Step::Chosen(a) => {
                self.popup = None;
                self.menus_closed();
                self.act(a)
            }
            Step::Closed => {
                self.popup = None;
                self.menus_closed();
                Outcome::Redraw
            }
            Step::Redraw => Outcome::Redraw,
            Step::None => Outcome::None,
        }
    }

    fn act(&mut self, act: Option<Act>) -> Outcome {
        match act {
            Some(Act::Out(o)) => o,
            Some(Act::Rename) => {
                self.shell.focus = Part::List;
                self.shell.cmdbar.blur();
                self.begin_rename()
            }
            None => Outcome::Redraw,
        }
    }

    pub fn press(&mut self, at: Click, button: u32, s: &Snapshot, ctx: &Ctx) -> Outcome {
        let (x, y) = (at.x, at.y);
        if let Some(p) = self.popup.as_mut() {
            let step = p.press(x, y, ctx);
            return self.popup_step(step);
        }
        let (pane_r, list_r) = self.layout(ctx);
        if let Some((i, _)) = &self.list.view.edit {
            let lay = self.list.layout(list_r, ctx);
            let r = self
                .list
                .view
                .edit_box(&lay, *i, &ctx.text, ctx.theme.fonts.size_px);
            if r.contains(x, y) {
                return match button {
                    BTN_MIDDLE => redraw(self.list.rename_middle_press(x, y, list_r, ctx)),
                    _ => Outcome::None,
                };
            }
            let out = self.commit_rename(s);
            if out != Outcome::Redraw {
                return out;
            }
        }
        if list_r.contains(x, y) {
            self.pane.focus = None;
            let press = self.list.press(at, button, list_r, ctx);
            self.set_pane(s);
            return match press {
                Press::Row(i) if button == BTN_RIGHT => {
                    self.open_menu(Some(i), x, y, s, ctx, false);
                    Outcome::Redraw
                }
                Press::Row(_) => Outcome::Redraw,
                Press::Activate(i) => match (self.names.get(i), self.scanner_at(i)) {
                    (Some(n), _) => Outcome::Open(n.clone()),
                    (None, Some(d)) => Outcome::Scanner(d.name.clone()),
                    (None, None) => Outcome::Redraw,
                },
                Press::Background => {
                    if button == BTN_RIGHT {
                        self.open_menu(None, x, y, s, ctx, false);
                    }
                    Outcome::Redraw
                }
                Press::Column(_) | Press::Redraw => Outcome::Redraw,
                Press::None => Outcome::None,
            };
        }
        if pane_r.contains(x, y) && button == BTN_LEFT {
            let lay = self.pane_layout(ctx);
            let hit = taskpane::hit(&self.pane, &lay, x, y);
            let ev = self.pane.click(hit, &lay);
            return self.pane_event(ev);
        }
        Outcome::None
    }

    /// What a task pane link or header does, clicked or pressed.
    fn pane_event(&mut self, ev: taskpane::Event) -> Outcome {
        match ev {
            taskpane::Event::Row(TASKS, j) => {
                let a = self.tasks.get(j).cloned().flatten();
                self.act(a)
            }
            taskpane::Event::None => Outcome::None,
            _ => Outcome::Redraw,
        }
    }

    /// Outside the shell layout, Tab and F6 trade the keyboard between the list and the task
    /// pane ([`TaskPane::tab_key`]), and the pane takes its keys while it holds it. `None` for the
    /// list's keys.
    fn pane_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Outcome> {
        if k.mods.ctrl || k.mods.alt || self.shell_layout(ctx).is_some() {
            return None;
        }
        let ev = match self.pane.tab_key(k.sym, k.mods.shift) {
            true => taskpane::Event::Redraw,
            false if self.pane.focus.is_some() => self.pane.key(k.sym)?,
            false => return None,
        };
        if ev == taskpane::Event::Redraw {
            let lay = self.pane_layout(ctx);
            self.pane.reveal(&lay);
        }
        Some(self.pane_event(ev))
    }

    fn open_menu(
        &mut self,
        row: Option<usize>,
        x: i32,
        y: i32,
        s: &Snapshot,
        ctx: &Ctx,
        by_keyboard: bool,
    ) {
        let scanner = row.and_then(|i| self.scanner_at(i)).map(|d| d.name.clone());
        let rows: Vec<(MenuItem, Option<Act>)> =
            match (row.and_then(|i| self.names.get(i)), scanner) {
                (None, Some(name)) => vec![(
                    item(&tr!("folder-properties"), true).bold(true),
                    Some(Act::Out(Outcome::Scanner(name))),
                )],
                (Some(name), _) => match s.printer(name) {
                    Some(p) => {
                        let prompts = self.prompts_for(name, s);
                        actions(p, s, true)
                            .into_iter()
                            .map(|(label, enabled, act)| {
                                if label.is_empty() {
                                    (MenuItem::Separator, None)
                                } else {
                                    let bold = label == tr!("folder-open");
                                    let shield = asks_admin(&act, prompts);
                                    let row = item(&label, enabled).bold(bold).shield(shield);
                                    (row, act.filter(|_| enabled))
                                }
                            })
                            .collect()
                    }
                    None => Vec::new(),
                },
                (None, None) => vec![
                    (
                        item(&tr!("folder-add-printer"), s.running).shield(self.prompts.any),
                        s.running.then_some(Act::Out(Outcome::Add)),
                    ),
                    (
                        item(&tr!("folder-refresh"), true),
                        Some(Act::Out(Outcome::Refresh)),
                    ),
                ],
            };
        self.popup_for = row.and_then(|i| self.names.get(i).cloned());
        self.popup = Popup::open(rows, x, y, ctx, by_keyboard);
    }

    pub fn motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> Outcome {
        if let Some(p) = self.popup.as_mut() {
            return redraw(p.motion(x, y, ctx));
        }
        let (pane_r, list_r) = self.layout(ctx);
        let moved = self.list.motion(x, y, list_r, ctx);
        let hit = pane_r.contains(x, y).then(|| {
            let lay = self.pane_layout(ctx);
            taskpane::hit(&self.pane, &lay, x, y)
        });
        let header = match hit {
            Some(taskpane::Hit::Header(i)) => Some(i),
            _ => None,
        };
        let link = match hit {
            Some(taskpane::Hit::Row(i, j)) => Some((i, j)),
            _ => None,
        };
        let lit = self.pane.hot_header != header || self.pane.hot != link;
        self.pane.hot_header = header;
        self.pane.hot = link;
        redraw(moved || lit)
    }

    pub fn release(&mut self, button: u32, ctx: &Ctx) -> Outcome {
        self.list.rename_release(button);
        redraw(self.list.release(ctx).redraw)
    }

    pub fn leave(&mut self, ctx: &Ctx) -> Outcome {
        let lit = self.pane.hot.is_some() || self.pane.hot_header.is_some();
        self.pane.hot = None;
        self.pane.hot_header = None;
        redraw(self.list.leave(ctx) || lit)
    }

    pub fn wheel(&mut self, rows: i32, ctx: &Ctx) -> Outcome {
        let (_, r) = self.layout(ctx);
        redraw(self.list.wheel(rows, r, ctx))
    }

    pub fn wheel_across(&mut self, cols: i32, ctx: &Ctx) -> Outcome {
        let (_, r) = self.layout(ctx);
        redraw(self.list.wheel_across(cols, r, ctx))
    }

    pub fn key(&mut self, k: &KeyInput, s: &Snapshot, ctx: &Ctx) -> Outcome {
        if let Some(p) = self.popup.as_mut() {
            let step = p.key(k, ctx);
            return self.popup_step(step);
        }
        if self.list.view.edit.is_some() {
            match k.sym {
                keysym::RETURN | keysym::KP_ENTER | keysym::TAB => return self.commit_rename(s),
                keysym::ESCAPE => {
                    self.list.view.edit = None;
                    return Outcome::Redraw;
                }
                _ => {}
            }
            if let (Some(key), Some((_, ed))) = (k.edit.clone(), self.list.view.edit.as_mut()) {
                ed.key(key);
            }
            return Outcome::Redraw;
        }
        if let Some(out) = self.shell_key(k, s, ctx) {
            return out;
        }
        if self.part() != Part::List {
            return Outcome::None;
        }
        if let Some(out) = self.pane_key(k, ctx) {
            return out;
        }
        if self.pane.focus.is_some() {
            return match k.sym {
                keysym::F5 => Outcome::Refresh,
                _ => Outcome::None,
            };
        }
        let (_, r) = self.layout(ctx);
        if let Some(moved) = self.list.key(k, r, ctx) {
            self.set_pane(s);
            return redraw(moved);
        }
        if let Some(d) = self.selected_scanner()
            && matches!(k.sym, keysym::RETURN | keysym::KP_ENTER)
        {
            return Outcome::Scanner(d.name.clone());
        }
        let name = self.selected_name().map(str::to_string);
        match (k.sym, name) {
            (keysym::RETURN | keysym::KP_ENTER, Some(n)) if k.mods.alt => Outcome::Properties(n),
            (keysym::RETURN | keysym::KP_ENTER, Some(n)) => Outcome::Open(n),
            (_, Some(n)) if k.is_delete() => Outcome::Delete(n),
            (keysym::F2, Some(_)) => self.begin_rename(),
            (keysym::F5, _) => Outcome::Refresh,
            (keysym::MENU, _) => self.menu_key(r, s, ctx),
            (keysym::F10, _) if k.mods.shift => self.menu_key(r, s, ctx),
            _ => Outcome::None,
        }
    }

    fn menu_key(&mut self, r: Rect, s: &Snapshot, ctx: &Ctx) -> Outcome {
        let (x, y) = self.list.menu_anchor(&self.list.layout(r, ctx));
        self.open_menu(self.list.selected(), x, y, s, ctx, true);
        Outcome::Redraw
    }

    /// Lights the row a drop at (`x`, `y`) prints on, or none; true when that changed. A row takes
    /// its own printer; the list's empty space and a point left of or above the window take the
    /// default printer, else the only one ([`target`]), and with neither
    /// [`Folder::drop_nowhere`] says why. The compositor hands a drop on the taskbar button over
    /// at [`reprisefs::dropdata::TASK_BUTTON_POINT`].
    pub fn drop_target(&mut self, at: Option<(i32, i32)>, ctx: &Ctx) -> bool {
        let mut nowhere = None;
        let row = at.and_then(|(x, y)| {
            let hit = if x < 0 || y < 0 {
                listview::Hit::Background
            } else {
                let (_, r) = self.layout(ctx);
                let lay = self.list.layout(r, ctx);
                self.list.view.hit(&lay, x, y)
            };
            match hit {
                listview::Hit::Row(i) if i < self.names.len() => Some(i),
                listview::Hit::Background => {
                    let names = self.all_names.iter().map(String::as_str);
                    match target(self.default.as_deref(), names) {
                        Ok(name) => self.names.iter().position(|n| n == name),
                        Err(no) => {
                            nowhere = Some(no);
                            None
                        }
                    }
                }
                _ => None,
            }
        });
        self.drop_nowhere = nowhere;
        std::mem::replace(&mut self.list.view.drop_row, row) != row
    }

    pub fn drop_nowhere(&self) -> Option<NoTarget> {
        self.drop_nowhere
    }

    pub fn drop_printer(&self) -> Option<&str> {
        self.list
            .view
            .drop_row
            .and_then(|i| self.names.get(i))
            .map(String::as_str)
    }

    /// A point inside printer `name`'s row.
    #[cfg(test)]
    pub fn row_point(&self, name: &str, ctx: &Ctx) -> Option<(i32, i32)> {
        let i = self.names.iter().position(|n| n == name)?;
        let (_, r) = self.layout(ctx);
        let lay = self.list.layout(r, ctx);
        Some((
            lay.body.x + 20,
            lay.body.y + lay.row_h() / 2 + i as i32 * lay.row_h(),
        ))
    }

    pub fn editing(&self) -> bool {
        self.list.view.edit.is_some()
    }

    pub fn draw(&mut self, c: &mut Canvas, ctx: &Ctx) {
        let sl = self.shell_layout(ctx);
        // The selection greys while the keyboard is off the list or a command's menu is open.
        self.list.view.inactive = match sl {
            Some(_) => self.part() != shell::Part::List || self.shell.cmdbar.menu_open(),
            None => self.pane.focus.is_some(),
        };
        if let Some(sl) = sl {
            self.draw_shell(c, &sl, ctx);
            if let Some(p) = &self.popup {
                p.draw(c, ctx);
            }
            return;
        }
        let (pane_r, list_r) = self.layout(ctx);
        c.fill_rect(c.bounds(), ctx.theme.colors.window);
        let pl = self.pane_layout(ctx);
        let paint = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        taskpane::draw(
            c,
            &ctx.text,
            &paint,
            &self.pane,
            &pl,
            ctx.theme.fonts.size_px,
        );
        taskpane::draw_gap(
            c,
            &paint,
            &pl,
            Rect::new(
                pane_r.right(),
                pane_r.y,
                list_r.x - pane_r.right(),
                pane_r.height,
            ),
        );
        self.list.draw(c, list_r, ctx);
        if let Some(p) = &self.popup {
            p.draw(c, ctx);
        }
    }

    /// A reader asked to see printer `row`; true when the list moved.
    pub fn reveal(&mut self, row: usize, ctx: &Ctx) -> bool {
        let (_, r) = self.layout(ctx);
        self.list.reveal(row, r, ctx)
    }

    pub fn access(&self, tree: &mut Tree, ctx: &Ctx) {
        if let Some(sl) = self.shell_layout(ctx) {
            return self.access_shell(tree, &sl, ctx);
        }
        let (_, list_r) = self.layout(ctx);
        let pl = self.pane_layout(ctx);
        let pane = taskpane::access(&self.pane, &pl, tree, ROOT);
        let lay = self.list.layout(list_r, ctx);
        let row = self.list.view.access_editing(
            &lay,
            &ctx.text,
            ctx.theme.fonts.size_px,
            tree,
            ROOT,
            "printers",
            &tr!("folder-list"),
        );
        let popup = self.popup.as_ref().map(|p| p.access(tree, ROOT));
        tree.set_focus(popup.or(pane).unwrap_or(row));
    }
}

fn redraw(changed: bool) -> Outcome {
    if changed {
        Outcome::Redraw
    } else {
        Outcome::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cups::{Job, JobState};
    use reprisekit::textedit::TextEdit;

    /// A press that never completes a double click.
    fn one(x: i32, y: i32) -> Click {
        Click {
            x,
            y,
            time: 0,
            double_ms: 0,
        }
    }

    pub(crate) fn printer(name: &str) -> Printer {
        Printer {
            name: name.into(),
            info: format!("{name} comment"),
            location: "Office".into(),
            make_model: "Generic IPP Everywhere".into(),
            accepting: true,
            ..Default::default()
        }
    }

    fn snap() -> Snapshot {
        let mut paused = printer("Laser");
        paused.state = PrinterState::Stopped;
        paused.reasons = vec!["paused".into()];
        Snapshot {
            running: true,
            printers: vec![printer("Inkjet"), paused],
            default: Some("Inkjet".into()),
            jobs: vec![Job {
                id: 4,
                printer: "Laser".into(),
                owner: "ann".into(),
                state: JobState::Held,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn ctx() -> Ctx {
        crate::tests::test_ctx(CLIENT)
    }

    fn folder(icon: Option<&Canvas>) -> Folder {
        let mut f = Folder::new();
        f.user = "ann".into();
        f.refresh(&snap(), icon);
        f
    }

    #[test]
    fn a_sideways_scroll_moves_a_list_wider_than_the_window() {
        let mut f = folder(None);
        let ctx = crate::tests::test_ctx((CLIENT.0 / 2, CLIENT.1));
        assert_eq!(f.wheel_across(3, &ctx), Outcome::Redraw);
        assert!(f.list.view.left > 0);
        assert_eq!(f.wheel_across(-30, &ctx), Outcome::Redraw);
        assert_eq!(f.list.view.left, 0);
    }

    fn row_point(f: &Folder, ctx: &Ctx, i: usize) -> (i32, i32) {
        let (_, r) = f.layout(ctx);
        let lay = f.list.layout(r, ctx);
        (
            lay.body.x + 20,
            lay.body.y + lay.row_h() / 2 + i as i32 * lay.row_h(),
        )
    }

    fn key(sym: u32) -> KeyInput {
        KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        }
    }

    fn task_texts(f: &Folder) -> Vec<(String, bool)> {
        match &f.pane.sections[TASKS].body {
            Body::Links(rows) => rows.iter().map(|r| (r.text.clone(), r.enabled)).collect(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn rows_show_documents_status_and_the_rest() {
        let f = folder(None);
        let cells: Vec<Vec<String>> = f.list.view.rows.iter().map(|r| r.cells.clone()).collect();
        assert_eq!(
            cells[1],
            [
                "Laser",
                "1",
                "Paused",
                "Laser comment",
                "Office",
                "Generic IPP Everywhere"
            ]
        );
        assert_eq!(cells[0][1], "0");
        assert_eq!(cells[0][2], "Ready");
    }

    #[test]
    fn an_aborted_document_cups_keeps_counts_and_can_be_cancelled() {
        let mut s = snap();
        s.aborted = vec![Job {
            id: 2,
            printer: "Inkjet".into(),
            owner: "ann".into(),
            state: JobState::Aborted,
            preserved: true,
            ..Default::default()
        }];
        let inkjet = &s.printers[0];
        assert_eq!(cells(inkjet, &s)[1], "1");
        assert!(details(Some(inkjet), &s).contains(&("Documents: 1".to_string(), false)));
        let cancel = actions(inkjet, &s, false)
            .into_iter()
            .find(|a| a.0 == "Cancel all documents")
            .expect("Cancel all documents");
        assert!(cancel.1, "Cancel all documents is enabled");
    }

    #[test]
    fn the_icons_wear_the_default_and_state_badges() {
        let mut icon = Canvas::new(16, 16);
        icon.fill_rect(icon.bounds(), reprisekit::theme::Color::rgb(0, 0, 255));
        let f = folder(Some(&icon));
        let inkjet = f.list.view.rows[0].icon.as_deref().unwrap();
        let laser = f.list.view.rows[1].icon.as_deref().unwrap();
        assert_eq!(
            inkjet,
            &printbadge::apply(&icon, &[Badge::Default]),
            "the default printer's check"
        );
        assert_eq!(laser, &printbadge::apply(&icon, &[Badge::Paused]));
        let mut err = printer("x");
        err.state = PrinterState::Stopped;
        err.reasons = vec!["media-empty-error".into()];
        assert_eq!(badges(&err, false), [Badge::Error]);
    }

    #[test]
    fn the_tasks_follow_the_selection() {
        let ctx = ctx();
        let s = snap();
        let mut f = folder(None);
        assert_eq!(task_texts(&f), [("Add a printer".to_string(), true)]);
        let (x, y) = row_point(&f, &ctx, 1);
        assert_eq!(f.press(one(x, y), BTN_LEFT, &s, &ctx), Outcome::Redraw);
        let texts: Vec<String> = task_texts(&f).into_iter().map(|t| t.0).collect();
        assert_eq!(
            texts,
            [
                "Add a printer",
                "See what's printing",
                "Set as default printer",
                "Resume printing",
                "Cancel all documents",
                "Share this printer",
                "Rename this printer",
                "Delete this printer",
                "Set printer properties"
            ]
        );
        let (x, y) = row_point(&f, &ctx, 0);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        let t = task_texts(&f);
        assert!(!t.iter().any(|(s, _)| s == "Set as default printer"));
        assert!(t.contains(&("Cancel all documents".to_string(), false)));
        assert!(t.contains(&("Pause printing".to_string(), true)));
        match &f.pane.sections[DETAILS].body {
            Body::Lines(l) => {
                assert_eq!(l[0], ("Inkjet".to_string(), true));
                assert_eq!(l[1], ("Default printer".to_string(), false));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_double_click_on_a_printer_opens_it() {
        let ctx = ctx();
        let s = snap();
        let mut f = folder(None);
        let (x, y) = row_point(&f, &ctx, 1);
        let at = |time| ctx.theme.metrics.click(x, y, time);
        assert_eq!(f.press(at(1000), BTN_LEFT, &s, &ctx), Outcome::Redraw);
        assert_eq!(
            f.press(at(1100), BTN_LEFT, &s, &ctx),
            Outcome::Open("Laser".into())
        );
    }

    #[test]
    fn a_task_link_acts_on_the_selection() {
        let ctx = ctx();
        let s = snap();
        let mut f = folder(None);
        let (x, y) = row_point(&f, &ctx, 1);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        let lay = f.pane_layout(&ctx);
        let r = lay.rows[TASKS][3];
        assert_eq!(
            f.press(one(r.x + 4, r.y + 4), BTN_LEFT, &s, &ctx),
            Outcome::Resume("Laser".into())
        );
        let r = lay.rows[TASKS][6];
        assert_eq!(
            f.press(one(r.x + 4, r.y + 4), BTN_LEFT, &s, &ctx),
            Outcome::Redraw
        );
        assert!(f.editing(), "Rename this printer opened the box");
    }

    #[test]
    fn tab_walks_the_task_pane_from_the_list_and_enter_runs_a_link() {
        use reprisekit::access::accesskit::Role;
        use reprisekit::controls::taskpane::Stop;
        let (ctx, s) = (ctx(), snap());
        let mut f = folder(None);
        let (x, y) = row_point(&f, &ctx, 1);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        let mut shift_tab = key(keysym::TAB);
        shift_tab.mods.shift = true;
        let greyed = |f: &mut Folder| {
            f.draw(&mut Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32), &ctx);
            f.list.view.inactive
        };
        let focused = |f: &Folder| {
            let mut tree = Tree::window("folder", CLIENT);
            f.access(&mut tree, &ctx);
            let n = tree.get(tree.focus()).expect("a focused node");
            (n.role(), tree.name_of(n))
        };
        assert_eq!(f.key(&shift_tab, &s, &ctx), Outcome::Redraw);
        assert_eq!(f.pane.focus, Some(Stop::Header(DETAILS)));
        assert!(
            greyed(&mut f),
            "the list greys while the pane holds the keyboard"
        );
        let title = f.pane.sections[DETAILS].title.clone();
        assert_eq!(focused(&f), (Role::Group, Some(title)));
        f.key(&key(keysym::TAB), &s, &ctx);
        assert_eq!(
            f.pane.focus, None,
            "Tab past the last stop gives the list back"
        );
        assert!(!greyed(&mut f));
        f.key(&key(keysym::TAB), &s, &ctx);
        assert_eq!(f.pane.focus, Some(Stop::Header(TASKS)));
        f.key(&key(keysym::DOWN), &s, &ctx);
        let link = match &f.pane.sections[TASKS].body {
            Body::Links(rows) => rows[0].text.clone(),
            Body::Lines(_) => unreachable!(),
        };
        assert_eq!(focused(&f), (Role::Link, Some(link)));
        assert_eq!(f.key(&key(keysym::RETURN), &s, &ctx), Outcome::Add);
        assert_eq!(f.key(&key(keysym::DELETE), &s, &ctx), Outcome::None);
        assert_eq!(f.key(&key(keysym::F5), &s, &ctx), Outcome::Refresh);
        for _ in 0..6 {
            f.key(&key(keysym::DOWN), &s, &ctx);
        }
        assert_eq!(f.pane.focus, Some(Stop::Row(TASKS, 6)));
        assert_eq!(f.key(&key(keysym::SPACE), &s, &ctx), Outcome::Redraw);
        assert!(f.editing(), "Rename this printer opened the box");
        assert_eq!(f.pane.focus, None, "the box holds the keyboard");
    }

    #[test]
    fn the_context_menu_acts_and_greys_what_does_not_apply() {
        let ctx = ctx();
        let s = snap();
        let mut f = folder(None);
        let (x, y) = row_point(&f, &ctx, 0);
        assert_eq!(f.press(one(x, y), BTN_RIGHT, &s, &ctx), Outcome::Redraw);
        assert!(f.popup.is_some());
        f.key(&key(keysym::DOWN), &s, &ctx);
        f.key(&key(keysym::DOWN), &s, &ctx);
        assert_eq!(
            f.key(&key(keysym::RETURN), &s, &ctx),
            Outcome::Pause("Inkjet".into())
        );
        assert!(f.popup.is_none());
        let (_, r) = f.layout(&ctx);
        f.press(one(r.x + 40, r.bottom() - 20), BTN_RIGHT, &s, &ctx);
        f.key(&key(keysym::DOWN), &s, &ctx);
        assert_eq!(f.key(&key(keysym::RETURN), &s, &ctx), Outcome::Add);
    }

    #[test]
    fn the_context_menu_shields_the_rows_that_ask_and_reads_the_shield_out() {
        use reprisekit::access::accesskit::Role;
        let ctx = ctx();
        let s = snap();
        let mut f = folder(None);
        f.shield(
            cups::Prompts {
                any: true,
                set_default: true,
                cancel_all: false,
            },
            &s,
        );
        let shielded = |f: &Folder| -> Vec<String> {
            let mut tree = Tree::window("folder", CLIENT);
            f.access(&mut tree, &ctx);
            (tree.nodes())
                .filter(|(_, n)| n.role() == Role::MenuItem)
                .filter(|(_, n)| n.description() == Some("Needs an administrator's password"))
                .filter_map(|(_, n)| tree.name_of(n))
                .collect()
        };
        let (x, y) = row_point(&f, &ctx, 1);
        f.press(one(x, y), BTN_RIGHT, &s, &ctx);
        assert_eq!(
            shielded(&f),
            [
                "Set as Default Printer",
                "Resume Printing",
                "Delete",
                "Rename"
            ]
        );
        f.key(&key(keysym::ESCAPE), &s, &ctx);
        let (_, r) = f.layout(&ctx);
        f.press(one(r.x + 40, r.bottom() - 20), BTN_RIGHT, &s, &ctx);
        assert_eq!(shielded(&f), ["Add Printer"]);
    }

    #[test]
    fn the_name_edit_takes_ctrl_c_x_v_offers_a_pick_and_pastes_a_middle_press_at_the_press() {
        use reprisekit::textedit::EditKey;
        let (ctx, s) = (ctx(), snap());
        let mut f = folder(None);
        let (x, y) = row_point(&f, &ctx, 0);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(f.key(&key(keysym::F2), &s, &ctx), Outcome::Redraw);
        let ctrl = |edit| KeyInput {
            sym: 0,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl: true,
                ..Default::default()
            },
            edit: Some(edit),
        };
        fn edit(f: &mut Folder) -> &mut TextEdit {
            &mut f.list.view.edit.as_mut().unwrap().1
        }
        edit(&mut f).set_selection(0, 3);
        assert_eq!(
            f.clipboard(&ctrl(EditKey::Copy), &ctx).copy.as_deref(),
            Some("Ink")
        );
        assert_eq!(
            f.clipboard(&ctrl(EditKey::Cut), &ctx).copy.as_deref(),
            Some("Ink")
        );
        assert!(f.clipboard(&ctrl(EditKey::Paste), &ctx).paste);
        assert_eq!(f.paste("Laser\nmore", &s), Outcome::Redraw);
        assert_eq!(edit(&mut f).text(), "Laserjet");

        edit(&mut f).key(EditKey::Home { select: false });
        edit(&mut f).key(EditKey::Right {
            select: true,
            word: false,
        });
        f.key_up(&key(keysym::SHIFT_L));
        let offered = repriseapp::keys::take_clipboard_for_tests().copy_primary;
        assert_eq!(offered.as_deref(), Some("L"));
        f.key_up(&KeyInput {
            sym: keysym::SHIFT_L,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        });
        assert_eq!(
            repriseapp::keys::take_clipboard_for_tests().copy_primary,
            None,
            "a pick is offered once"
        );

        let (_, list_r) = f.layout(&ctx);
        let lay = f.list.layout(list_r, &ctx);
        let box_r = f
            .list
            .view
            .edit_rect(&lay, 0, &ctx.text, ctx.theme.fonts.size_px);
        let at = (box_r.x + 2, box_r.y + box_r.height / 2);
        assert_eq!(
            f.press(one(at.0, at.1), BTN_MIDDLE, &s, &ctx),
            Outcome::Redraw
        );
        assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
        assert_eq!(f.paste("My ", &s), Outcome::Redraw);
        assert_eq!(edit(&mut f).text(), "My Laserjet");

        f.press(one(at.0, at.1), BTN_MIDDLE, &s, &ctx);
        f.key(&key(keysym::ESCAPE), &s, &ctx);
        assert_eq!(f.paste("late", &s), Outcome::None, "the box closed");
    }

    #[test]
    fn delete_with_ctrl_or_alt_held_deletes_no_printer() {
        let ctx = ctx();
        let s = snap();
        let mut f = folder(None);
        assert_eq!(f.key(&key(keysym::DOWN), &s, &ctx), Outcome::Redraw);
        for (ctrl, alt) in [(true, true), (true, false), (false, true)] {
            for shift in [false, true] {
                let mut k = key(keysym::DELETE);
                k.mods = repriseapp::Mods { ctrl, shift, alt };
                assert_eq!(f.key(&k, &s, &ctx), Outcome::None, "{:?}", k.mods);
            }
        }
        assert_eq!(
            f.key(&key(keysym::DELETE), &s, &ctx),
            Outcome::Delete("Inkjet".into())
        );
    }

    #[test]
    fn keys_open_delete_and_rename() {
        let ctx = ctx();
        let s = snap();
        let mut f = folder(None);
        assert_eq!(f.key(&key(keysym::DOWN), &s, &ctx), Outcome::Redraw);
        assert_eq!(
            f.key(&key(keysym::RETURN), &s, &ctx),
            Outcome::Open("Inkjet".into())
        );
        assert_eq!(
            f.key(&key(keysym::DELETE), &s, &ctx),
            Outcome::Delete("Inkjet".into())
        );
        let mut alt = key(keysym::RETURN);
        alt.mods.alt = true;
        assert_eq!(f.key(&alt, &s, &ctx), Outcome::Properties("Inkjet".into()));
        assert_eq!(f.key(&key(keysym::F2), &s, &ctx), Outcome::Redraw);
        if let Some((_, ed)) = f.list.view.edit.as_mut() {
            *ed = TextEdit::new("Front Desk", false);
        }
        assert_eq!(
            f.key(&key(keysym::RETURN), &s, &ctx),
            Outcome::Rename {
                old: "Inkjet".into(),
                new: "Front_Desk".into()
            }
        );
        assert!(!f.editing());
        f.key(&key(keysym::F2), &s, &ctx);
        assert_eq!(f.key(&key(keysym::ESCAPE), &s, &ctx), Outcome::Redraw);
        assert!(!f.editing());
    }

    #[test]
    fn names_are_checked_before_a_rename() {
        let s = snap();
        assert_eq!(check_name("Inkjet", "Inkjet", &s), Ok(None));
        assert_eq!(check_name("Inkjet", "  ", &s), Ok(None));
        assert_eq!(
            check_name("Inkjet", "Big Office", &s),
            Ok(Some("Big_Office".into()))
        );
        for bad in [
            "a/b", "a@b", "a\\b", "a?b", "a'b", "a\"b", "a#b", "a\u{7f}b", "a\nb",
        ] {
            assert_eq!(
                check_name("Inkjet", bad, &s),
                Err(
                    "A printer name cannot contain any of these characters: / \\ # ? ' \" @".into()
                ),
                "{bad:?}"
            );
        }
        assert_eq!(
            check_name("Inkjet", "laser", &s),
            Err("There is already a printer called Laser.".into())
        );
        assert_eq!(
            check_name("Laser", "LASER", &s),
            Err("LASER differs from Laser only in case, which printer names ignore.".into())
        );
        assert!(check_name("Inkjet", &"x".repeat(128), &s).is_err());
    }

    #[test]
    fn tasks_that_ask_for_an_administrator_wear_the_shield() {
        let ctx = ctx();
        let s = snap();
        let mut f = folder(None);
        let shielded = |f: &Folder| -> Vec<String> {
            match &f.pane.sections[TASKS].body {
                Body::Links(rows) => (rows.iter().filter(|r| r.shield))
                    .map(|r| r.text.clone())
                    .collect(),
                other => panic!("{other:?}"),
            }
        };
        assert!(shielded(&f).is_empty(), "no shield until asked");
        let pkexec = cups::Prompts {
            any: true,
            set_default: false,
            cancel_all: true,
        };
        f.shield(pkexec, &s);
        assert_eq!(shielded(&f), ["Add a printer"]);
        let (x, y) = row_point(&f, &ctx, 1);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(
            shielded(&f),
            [
                "Add a printer",
                "Resume printing",
                "Cancel all documents",
                "Rename this printer",
                "Delete this printer"
            ],
            "the account sets its own default"
        );
        let (x, y) = row_point(&f, &ctx, 0);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(
            shielded(&f),
            [
                "Add a printer",
                "Pause printing",
                "Cancel all documents",
                "Rename this printer",
                "Delete this printer"
            ]
        );
        let helper = cups::Prompts {
            any: true,
            set_default: true,
            cancel_all: false,
        };
        f.shield(helper, &s);
        let (x, y) = row_point(&f, &ctx, 1);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(
            shielded(&f),
            [
                "Add a printer",
                "Set as default printer",
                "Resume printing",
                "Rename this printer",
                "Delete this printer"
            ],
            "cancelling asks only for other people's documents"
        );
        f.user = "bob".into();
        f.shield(helper, &s);
        assert!(shielded(&f).contains(&"Cancel all documents".to_string()));
        let (x, y) = row_point(&f, &ctx, 0);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert!(
            !shielded(&f).contains(&"Cancel all documents".to_string()),
            "ann's document waits on the other printer"
        );
        f.shield(cups::Prompts::default(), &s);
        assert!(shielded(&f).is_empty());
    }

    #[test]
    fn details_say_when_cups_is_not_running() {
        let mut f = Folder::new();
        f.refresh(&Snapshot::default(), None);
        assert_eq!(task_texts(&f), [("Add a printer".to_string(), false)]);
        match &f.pane.sections[DETAILS].body {
            Body::Lines(l) => assert_eq!(l[0].0, "The printing service (CUPS) is not running"),
            other => panic!("{other:?}"),
        }
    }

    fn scanners() -> Vec<Device> {
        vec![Device {
            name: "test:0".into(),
            vendor: "Noname".into(),
            model: "frontend-tester".into(),
            kind: "virtual device".into(),
        }]
    }

    #[test]
    fn scanners_follow_the_printers_under_their_own_group() {
        let (ctx, s) = (ctx(), snap());
        let mut f = folder(None);
        assert!(f.list.view.groups.is_empty(), "no scanners, no groups");
        f.set_scanners(scanners(), &s);
        let groups: Vec<(String, usize)> = (f.list.view.groups.iter())
            .map(|g| (g.title.clone(), g.first))
            .collect();
        assert_eq!(
            groups,
            [("Printers".into(), 0), ("Scanners".into(), 2)],
            "two printers, then the scanner"
        );
        assert_eq!(
            f.list.view.rows[2].cells,
            [
                "frontend-tester",
                "",
                "",
                "virtual device",
                "",
                "frontend-tester"
            ]
        );
        let (_, r) = f.layout(&ctx);
        let lay = f.list.layout(r, &ctx);
        let (x, y) = (
            lay.body.x + 20,
            lay.body.y + 2 * lay.group_h() + 2 * lay.row_h() + lay.row_h() / 2,
        );
        let at = |time| ctx.theme.metrics.click(x, y, time);
        assert_eq!(f.press(at(1000), BTN_LEFT, &s, &ctx), Outcome::Redraw);
        assert_eq!(f.selected_name(), None, "a scanner is no printer");
        assert_eq!(
            task_texts(&f),
            [
                ("Add a printer".into(), true),
                ("View scanner properties".into(), true)
            ]
        );
        assert_eq!(
            f.press(at(1100), BTN_LEFT, &s, &ctx),
            Outcome::Scanner("test:0".into()),
            "a double click shows its properties"
        );
        assert_eq!(
            f.key(&key(keysym::RETURN), &s, &ctx),
            Outcome::Scanner("test:0".into())
        );
        assert_eq!(f.key(&key(keysym::DELETE), &s, &ctx), Outcome::None);
        f.refresh(&s, None);
        assert_eq!(
            f.selected_scanner().map(|d| d.name.as_str()),
            Some("test:0")
        );
    }

    #[test]
    fn two_scanners_of_one_model_are_listed_with_their_device_names() {
        let (s, mut f) = (snap(), folder(None));
        let mut two = scanners();
        two.push(Device {
            name: "test:1".into(),
            ..two[0].clone()
        });
        f.set_scanners(two, &s);
        let names: Vec<&str> = (f.list.view.rows[2..].iter())
            .map(|r| r.cells[0].as_str())
            .collect();
        assert_eq!(
            names,
            ["frontend-tester (test:0)", "frontend-tester (test:1)"]
        );
        assert_eq!(
            f.scanner_label(f.scanner("test:1").unwrap()),
            "frontend-tester (test:1)"
        );
    }

    #[test]
    fn a_scanner_s_details_name_what_sane_gives() {
        let mut d = scanners().remove(0);
        assert_eq!(
            scanner_details(&d),
            [
                "Model: frontend-tester",
                "Type: virtual device",
                "Device: test:0"
            ],
            "SANE's Noname is no manufacturer"
        );
        d.vendor = "Acme".into();
        assert_eq!(scanner_details(&d)[0], "Manufacturer: Acme");
        d.vendor.clear();
        d.kind = " ".into();
        assert_eq!(
            scanner_details(&d),
            ["Model: frontend-tester", "Device: test:0"]
        );
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_folder() {
        let ctx = ctx();
        let mut icon = Canvas::new(16, 16);
        icon.fill_rect(Rect::new(1, 4, 14, 8), ctx.theme.colors.button_shadow);
        let mut f = folder(Some(&icon));
        f.list.view.selection.set_only(Some(1));
        f.set_pane(&snap());
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        f.draw(&mut c, &ctx);
        reprisekit::raster::write_preview(&c, "printers-folder.png");
    }
}
