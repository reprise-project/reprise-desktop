//! Printers: a task pane beside a Details list of the CUPS printers, or under Glass the shell
//! layout ([`shell`]), in client coordinates.

use repriseapp::ctxmenu::item;
use repriseapp::folderwin::{self, FolderWin, LIST_X, Parts};
use repriseapp::print::cups::{NoTarget, target};
use repriseapp::print::login_name;
use repriseapp::scan::Device;
use repriseapp::{Ctx, KeyInput};
use reprisekit::art::printbadge::{self, Badge};
use reprisekit::controls::listview::{self, Column};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::shellview;
use reprisekit::controls::taskpane::{self, Body, Section};
use reprisekit::names::holds;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::keysym;
use reprisekit::tr;
use std::ffi::OsString;
use std::ops::{Deref, DerefMut};

use crate::cups::{self, Printer, PrinterState, Snapshot};
use crate::worker::Cmd;

mod shell;

pub const CLIENT: (i32, i32) = (900, 480);

const NAME_W: i32 = 170;
const DOCS_W: i32 = 84;
const STATUS_W: i32 = 130;
const COMMENT_W: i32 = 110;
const LOCATION_W: i32 = 100;
const MODEL_W: i32 = CLIENT.0 - LIST_X - (NAME_W + DOCS_W + STATUS_W + COMMENT_W + LOCATION_W);

const TASKS: usize = 0;
const DETAILS: usize = 1;

const DOWN_PAD: i32 = 8;
const DOWN_LINE_H: i32 = 15;

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    None,
    Redraw,
    Add,
    Refresh,
    Open(String),
    Do(Cmd),
    Sharing(String),
    Properties(String),
    /// Scanner `name`'s Properties, by its device name.
    Scanner(String),
    Delete(String),
    /// The folder opens the name's edit itself and never hands this to the host.
    EditName,
    Rename {
        old: String,
        new: String,
    },
    BadName(String),
    Spawn(Vec<OsString>),
    NotFound(String),
}

impl folderwin::Outcome for Outcome {
    const NONE: Outcome = Outcome::None;
    const REDRAW: Outcome = Outcome::Redraw;
    const REFRESH: Outcome = Outcome::Refresh;
    const SPAWN: fn(Vec<OsString>) -> Outcome = Outcome::Spawn;
    const NOT_FOUND: fn(String) -> Outcome = Outcome::NotFound;
}

fn badges(p: &Printer, default: bool) -> Vec<Badge> {
    let mut b = Vec::new();
    if default {
        b.push(Badge::Default);
    }
    if p.state == PrinterState::Stopped {
        b.push(if p.paused() { Badge::Paused } else { Badge::Error });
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

fn actions(p: &Printer, s: &Snapshot, menu: bool) -> Vec<(String, bool, Option<Outcome>)> {
    let name = &p.name;
    let send = |cmd: Cmd| Some(Outcome::Do(cmd));
    let is_default = s.default.as_deref() == Some(name.as_str());
    let jobs = s.documents_of(name).next().is_some();
    let stopped = p.state == PrinterState::Stopped;
    let mut rows = Vec::new();
    if menu {
        rows.push((tr!("folder-open"), true, Some(Outcome::Open(name.clone()))));
        rows.push((String::new(), false, None));
        rows.push((tr!("folder-set-default"), !is_default, send(Cmd::SetDefault(name.clone()))));
        rows.push(if stopped {
            (tr!("folder-resume"), true, send(Cmd::Resume(name.clone())))
        } else {
            (tr!("folder-pause"), true, send(Cmd::Pause(name.clone())))
        });
        rows.push((tr!("folder-cancel-all"), jobs, send(Cmd::CancelAll(name.clone()))));
        rows.push((tr!("folder-sharing"), true, Some(Outcome::Sharing(name.clone()))));
        rows.push((String::new(), false, None));
        rows.push((tr!("folder-delete"), true, Some(Outcome::Delete(name.clone()))));
        rows.push((tr!("folder-rename"), true, Some(Outcome::EditName)));
        rows.push((String::new(), false, None));
        rows.push((tr!("folder-properties"), true, Some(Outcome::Properties(name.clone()))));
        return rows;
    }
    rows.push((tr!("folder-task-open"), true, Some(Outcome::Open(name.clone()))));
    if !is_default {
        rows.push((tr!("folder-task-set-default"), true, send(Cmd::SetDefault(name.clone()))));
    }
    rows.push(if stopped {
        (tr!("folder-task-resume"), true, send(Cmd::Resume(name.clone())))
    } else {
        (tr!("folder-task-pause"), true, send(Cmd::Pause(name.clone())))
    });
    rows.push((tr!("folder-task-cancel-all"), jobs, send(Cmd::CancelAll(name.clone()))));
    rows.push((tr!("folder-task-share"), true, Some(Outcome::Sharing(name.clone()))));
    rows.push((tr!("folder-task-rename"), true, Some(Outcome::EditName)));
    rows.push((tr!("folder-task-delete"), true, Some(Outcome::Delete(name.clone()))));
    rows.push((tr!("folder-task-properties"), true, Some(Outcome::Properties(name.clone()))));
    rows
}

fn asks_admin(act: &Option<Outcome>, prompts: cups::Prompts) -> bool {
    match act {
        Some(
            Outcome::Add
            | Outcome::Delete(_)
            | Outcome::EditName
            | Outcome::Do(Cmd::Pause(_) | Cmd::Resume(_)),
        ) => prompts.any,
        Some(Outcome::Do(Cmd::SetDefault(_))) => prompts.set_default,
        Some(Outcome::Do(Cmd::CancelAll(_))) => prompts.cancel_all,
        _ => false,
    }
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScannerFact {
    Maker,
    Model,
    Kind,
    Device,
}

/// Empty ones are left out.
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

/// Why there are no printers to show, as lines and whether each is bold; none while cupsd answers.
fn down(s: &Snapshot) -> Vec<(String, bool)> {
    if s.running {
        return Vec::new();
    }
    match &s.unread {
        None => vec![(tr!("folder-reading"), true)],
        Some(cups::Error::NotRunning) => vec![
            (tr!("folder-cups-not-running"), true),
            (String::new(), false),
            (tr!("folder-cups-install"), false),
        ],
        Some(why) => vec![(why.text(), true)],
    }
}

fn details(p: Option<&Printer>, s: &Snapshot) -> Vec<(String, bool)> {
    if !s.running {
        return down(s);
    }
    match p {
        Some(p) => {
            let docs = s.documents_of(&p.name).count();
            let mut l = vec![(p.name.clone(), true)];
            if s.default.as_deref() == Some(p.name.as_str()) {
                l.push((tr!("folder-default-printer"), false));
            }
            l.push((tr!("folder-detail-status", status = p.status_word()), false));
            l.push((tr!("folder-detail-documents", count = docs), false));
            if !p.make_model.is_empty() {
                l.push((tr!("folder-detail-model", model = p.make_model.as_str()), false));
            }
            if !p.location.is_empty() {
                l.push((tr!("folder-detail-location", location = p.location.as_str()), false));
            }
            l
        }
        None if s.printers.is_empty() => vec![
            (tr!("folder-printers"), true),
            (String::new(), false),
            (tr!("folder-no-printers"), false),
        ],
        None => vec![(tr!("folder-printers"), true), (tr!("folder-system-folder"), false)],
    }
}

/// Spaces turn into underscores, as cupsd takes none. `Ok(None)` for an empty or unchanged name,
/// which renames nothing.
pub fn check_name(old: &str, typed: &str, s: &Snapshot) -> Result<Option<String>, String> {
    let name = typed.trim().replace(' ', "_");
    if name.is_empty() || name == old {
        return Ok(None);
    }
    if name.len() > 127 {
        return Err(tr!("folder-name-too-long"));
    }
    if name.starts_with('-') {
        return Err(tr!("folder-name-hyphen"));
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
    win: Parts<Outcome>,
    /// The printers shown: under the shell layout, those the search keeps of `all_names`.
    names: Vec<String>,
    all_names: Vec<String>,
    all_cells: Vec<listview::Row>,
    default: Option<String>,
    /// Why a drop on the list's empty space has no printer to print on ([`Folder::drop_target`]).
    drop_nowhere: Option<NoTarget>,
    tasks: Vec<Option<Outcome>>,
    /// [`down`] of the last snapshot.
    down: Vec<(String, bool)>,
    prompts: cups::Prompts,
    /// The login name, whose own documents cancel without a password.
    user: String,
    /// The printer icon at [`reprisekit::controls::detailspane::ICON`] px, for the details pane.
    pub folder_icon: Option<Canvas>,
    /// The scanners SANE found, and those the search keeps, listed after the printers.
    scanners: Vec<Device>,
    shown_scanners: Vec<Device>,
    /// Each of `scanners`' [`repriseapp::scan::labels`].
    scanner_labels: Vec<String>,
    pub scanner_icon: Option<Canvas>,
    /// A scanner at [`reprisekit::controls::detailspane::ICON`] px, for the details pane.
    pub scanner_pane_icon: Option<Canvas>,
}

impl Default for Folder {
    fn default() -> Folder {
        Folder::new()
    }
}

impl Deref for Folder {
    type Target = Parts<Outcome>;
    fn deref(&self) -> &Parts<Outcome> {
        &self.win
    }
}

impl DerefMut for Folder {
    fn deref_mut(&mut self) -> &mut Parts<Outcome> {
        &mut self.win
    }
}

impl Folder {
    pub fn new() -> Folder {
        let sections = vec![
            Section::links(tr!("folder-tasks"), Vec::new()),
            Section::lines(tr!("folder-details"), Vec::new()),
        ];
        let columns = vec![
            Column::new(&tr!("folder-column-name"), NAME_W),
            Column::new(&tr!("folder-column-documents"), DOCS_W),
            Column::new(&tr!("folder-column-status"), STATUS_W),
            Column::new(&tr!("folder-column-comments"), COMMENT_W),
            Column::new(&tr!("folder-column-location"), LOCATION_W),
            Column::new(&tr!("folder-column-model"), MODEL_W),
        ];
        Folder {
            win: Parts::new(Folder::ME, sections, columns),
            names: Vec::new(),
            all_names: Vec::new(),
            all_cells: Vec::new(),
            default: None,
            drop_nowhere: None,
            tasks: Vec::new(),
            down: down(&Snapshot::default()),
            prompts: cups::Prompts::default(),
            user: login_name(),
            folder_icon: None,
            scanners: Vec::new(),
            shown_scanners: Vec::new(),
            scanner_labels: Vec::new(),
            scanner_icon: None,
            scanner_pane_icon: None,
        }
    }

    pub fn refresh(&mut self, s: &Snapshot, icon: Option<&Canvas>) {
        self.close_stale_menu(|name| s.printer(name).is_some());
        self.all_names = s.printers.iter().map(|p| p.name.clone()).collect();
        self.default = s.default.clone();
        self.all_cells = s
            .printers
            .iter()
            .map(|p| {
                let is_default = s.default.as_deref() == Some(p.name.as_str());
                listview::Row::new(
                    icon.map(|i| std::rc::Rc::new(printbadge::apply(i, &badges(p, is_default)))),
                    cells(p, s),
                )
            })
            .collect();
        self.filter(s);
    }

    pub fn selected_name(&self) -> Option<&str> {
        self.list.selected().and_then(|i| self.names.get(i)).map(String::as_str)
    }

    fn selected<'a>(&self, s: &'a Snapshot) -> Option<&'a Printer> {
        s.printer(self.selected_name()?)
    }

    pub fn set_scanners(&mut self, scanners: Vec<Device>, s: &Snapshot) {
        self.scanner_labels = repriseapp::scan::labels(&scanners);
        self.scanners = scanners;
        self.filter(s);
    }

    pub fn scanner(&self, name: &str) -> Option<&Device> {
        self.scanners.iter().find(|d| d.name == name)
    }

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
        self.set_details(s);
    }

    pub fn shield(&mut self, prompts: cups::Prompts, s: &Snapshot) {
        self.prompts = prompts;
        self.set_details(s);
    }

    pub fn prompts_for(&self, name: &str, s: &Snapshot) -> cups::Prompts {
        self.prompts.for_queue(s.documents_of(name), &self.user)
    }

    pub fn fit_columns(&mut self, ctx: &Ctx) {
        let (_, r) = self.layout(ctx);
        self.list.fit_last(r, ctx);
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

    /// Lights the row a drop at (`x`, `y`) prints on; true when that changed. The list's empty
    /// space and a point left of or above the window ([`reprisefs::dropdata::TASK_BUTTON_POINT`])
    /// take the default printer, else the only one ([`target`]); with neither
    /// [`Folder::drop_nowhere`] says why.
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
        self.list.view.drop_row.and_then(|i| self.names.get(i)).map(String::as_str)
    }

    #[cfg(test)]
    pub fn row_point(&self, name: &str, ctx: &Ctx) -> Option<(i32, i32)> {
        let i = self.names.iter().position(|n| n == name)?;
        let (_, r) = self.layout(ctx);
        let lay = self.list.layout(r, ctx);
        Some((lay.body.x + 20, lay.body.y + lay.row_h() / 2 + i as i32 * lay.row_h()))
    }

    /// A reader asked to see printer `row`; true when the list moved.
    pub fn reveal(&mut self, row: usize, ctx: &Ctx) -> bool {
        let (_, r) = self.layout(ctx);
        self.list.reveal(row, r, ctx)
    }
}

impl FolderWin for Folder {
    type Outcome = Outcome;
    type Snapshot = Snapshot;
    const ME: &'static str = "reprise-printers.desktop";
    const LIST: &'static str = "printers";

    fn list_name() -> String {
        tr!("folder-printers")
    }

    /// Once there are scanners, each kind goes under its group's header.
    fn filter(&mut self, s: &Snapshot) {
        let keep = self.selected_name().map(str::to_string);
        let keep_scanner = self.selected_scanner().map(|d| d.name.clone());
        let edit = (self.list.view.edit.as_ref()).and_then(|(i, _)| self.names.get(*i).cloned());
        let want = self.win.shell.nav.row.search.text().trim();
        let shown: Vec<usize> =
            (0..self.all_names.len()).filter(|&i| holds(&self.all_names[i], want)).collect();
        self.names = shown.iter().map(|&i| self.all_names[i].clone()).collect();
        let at = |name: Option<String>| name.and_then(|k| self.names.iter().position(|n| *n == k));
        let (sel, edit_at) = (at(keep), at(edit));
        self.shown_scanners = (self.scanners.iter())
            .filter(|d| holds(&self.scanner_label(d), want))
            .cloned()
            .collect();
        let printers = self.names.len();
        let sel = sel.or_else(|| {
            let name = keep_scanner?;
            Some(printers + self.shown_scanners.iter().position(|d| d.name == name)?)
        });
        let icon = self.scanner_icon.as_ref().map(|i| std::rc::Rc::new(i.clone()));
        let scanner_rows: Vec<listview::Row> = (self.shown_scanners.iter())
            .map(|d| listview::Row::new(icon.clone(), scanner_cells(d, &self.scanner_label(d))))
            .collect();
        let view = &mut self.win.list.view;
        view.rows = shown.iter().map(|&i| self.all_cells[i].clone()).collect();
        view.rows.extend(scanner_rows);
        view.groups = match self.shown_scanners.len() {
            0 => Vec::new(),
            _ => [(printers > 0).then(|| (tr!("folder-printers"), 0))]
                .into_iter()
                .flatten()
                .chain([(tr!("folder-group-scanners"), printers)])
                .map(|(title, first)| listview::Group { title, first })
                .collect(),
        };
        let missed = s.running && !want.is_empty() && view.rows.is_empty();
        view.note = missed.then(shellview::no_match);
        view.top = view.top.min(view.rows.len().saturating_sub(1));
        match (edit_at, view.edit.as_mut()) {
            (Some(j), Some((i, _))) => *i = j,
            _ => view.edit = None,
        }
        self.list.reselect(sel);
        self.set_details(s);
    }

    fn set_details(&mut self, s: &Snapshot) {
        let mut rows = vec![taskpane::Row {
            icon: None,
            text: tr!("folder-task-add"),
            enabled: s.running,
            shield: self.prompts.any,
        }];
        let mut acts = vec![Some(Outcome::Add)];
        let scanner = self.selected_scanner().cloned();
        if let Some(d) = &scanner {
            rows.push(taskpane::Row {
                icon: None,
                text: tr!("folder-task-scanner-properties"),
                enabled: true,
                shield: false,
            });
            acts.push(Some(Outcome::Scanner(d.name.clone())));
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
        self.down = down(s);
        self.sync_shell(s);
    }

    fn key_at(&self, row: usize) -> Option<String> {
        self.names.get(row).cloned()
    }

    fn menu(&self, row: Option<usize>, s: &Snapshot) -> Vec<(MenuItem, Option<Outcome>)> {
        if let Some(d) = row.and_then(|i| self.scanner_at(i)) {
            let scanner = Outcome::Scanner(d.name.clone());
            return vec![(item(&tr!("folder-properties"), true).bold(true), Some(scanner))];
        }
        let Some(name) = row.and_then(|i| self.names.get(i)) else {
            let add = item(&tr!("folder-add-printer"), s.running).shield(self.prompts.any);
            return vec![
                (add, s.running.then_some(Outcome::Add)),
                (item(&tr!("folder-refresh"), true), Some(Outcome::Refresh)),
            ];
        };
        let prompts = self.prompts_for(name, s);
        (s.printer(name).into_iter().flat_map(|p| actions(p, s, true)))
            .map(|(label, enabled, act)| {
                if label.is_empty() {
                    return (MenuItem::Separator, None);
                }
                let bold = matches!(act, Some(Outcome::Open(_)));
                let shield = asks_admin(&act, prompts);
                let row = item(&label, enabled).bold(bold).shield(shield);
                (row, act.filter(|_| enabled))
            })
            .collect()
    }

    fn organize(&self, _: &Snapshot) -> Vec<(MenuItem, Option<Outcome>)> {
        shell::organize(self.selected_name(), self.prompts)
    }

    fn task(&self, _: usize, i: usize, _: &Snapshot) -> Option<Outcome> {
        self.tasks.get(i).cloned().flatten()
    }

    fn activate(&mut self, row: usize, _: &Snapshot) -> Outcome {
        match (self.names.get(row), self.scanner_at(row)) {
            (Some(n), _) => Outcome::Open(n.clone()),
            (None, Some(d)) => Outcome::Scanner(d.name.clone()),
            (None, None) => Outcome::Redraw,
        }
    }

    fn act(&mut self, picked: Option<Outcome>, _: &Snapshot) -> Outcome {
        match picked {
            Some(Outcome::EditName) => {
                self.focus_list();
                self.begin_rename()
            }
            picked => picked.unwrap_or(Outcome::Redraw),
        }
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
            Err(why) => {
                self.list.begin_rename(i, ed.text());
                Outcome::BadName(why)
            }
        }
    }

    fn row_key(&mut self, k: &KeyInput, _: &Snapshot) -> Outcome {
        if let Some(d) = self.selected_scanner()
            && k.is_enter()
        {
            return Outcome::Scanner(d.name.clone());
        }
        match self.selected_name().map(str::to_string) {
            Some(n) if k.is_enter() => Outcome::Properties(n),
            Some(n) if k.is_delete() => Outcome::Delete(n),
            Some(_) if k.sym == keysym::F2 => self.begin_rename(),
            _ => Outcome::None,
        }
    }

    fn down_lines(&self, list: Rect, ctx: &Ctx) -> Vec<(Rect, String, bool)> {
        let (u, px) = (ctx.theme.text, ctx.theme.fonts.size_px);
        let body = self.list.layout(list, ctx).body;
        let (pad, line_h) = (u.len(DOWN_PAD), u.len(DOWN_LINE_H));
        let w = (body.width - 2 * pad).max(1);
        let mut y = body.y + pad;
        let mut out = Vec::new();
        for (text, bold) in &self.down {
            let lines = reprisekit::text::wrap_bold(&ctx.text, text, w, px, *bold);
            // An empty text is a gap of one line.
            let end = y + line_h * lines.len().max(1) as i32;
            for line in lines {
                out.push((Rect::new(body.x + pad, y, w, line_h), line, *bold));
                y += line_h;
            }
            y = end;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cups::{Job, JobState};
    use repriseapp::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, PointerInput};
    use reprisekit::access::Tree;
    use reprisekit::access::accesskit::Role;
    use reprisekit::pointer::Click;
    use reprisekit::textedit::TextEdit;

    /// A press that never completes a double click.
    fn one(x: i32, y: i32) -> Click {
        Click { x, y, time: 0, double_ms: 0 }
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
        (lay.body.x + 20, lay.body.y + lay.row_h() / 2 + i as i32 * lay.row_h())
    }

    fn key(sym: u32) -> KeyInput {
        KeyInput::for_tests(sym, repriseapp::Mods::default())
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
            ["Laser", "1", "Paused", "Laser comment", "Office", "Generic IPP Everywhere"]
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
        assert_eq!(inkjet, &printbadge::apply(&icon, &[Badge::Default]));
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
        assert_eq!(f.press(at(1100), BTN_LEFT, &s, &ctx), Outcome::Open("Laser".into()));
    }

    #[test]
    fn a_task_link_acts_on_the_selection() {
        let ctx = ctx();
        let s = snap();
        let mut f = folder(None);
        let (x, y) = row_point(&f, &ctx, 1);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        let lay = f.pane_layout(&ctx);
        let r = lay.sections[TASKS].links[3].row;
        assert_eq!(
            f.press(one(r.x + 4, r.y + 4), BTN_LEFT, &s, &ctx),
            Outcome::Do(Cmd::Resume("Laser".into()))
        );
        let r = lay.sections[TASKS].links[6].row;
        assert_eq!(f.press(one(r.x + 4, r.y + 4), BTN_LEFT, &s, &ctx), Outcome::Redraw);
        assert!(f.editing(), "Rename this printer opened the box");
    }

    #[test]
    fn a_short_windows_task_pane_scrolls_by_its_thumb_and_its_links_light() {
        let (mut ctx, s) = (ctx(), snap());
        ctx.size.1 = 100;
        let mut f = folder(None);
        let lay = f.pane_layout(&ctx);
        let link = lay.sections[TASKS].links[0].target;
        assert_eq!(f.motion(link.x + 2, link.y + 2, &ctx), Outcome::Redraw);
        assert_eq!(f.pane.hot, Some((TASKS, 0)));
        assert_eq!(f.leave(&ctx), Outcome::Redraw);
        let sb = lay.scrollbar.expect("the tasks do not fit");
        f.press(one(sb.x + 2, sb.y + sb.width + 4), BTN_LEFT, &s, &ctx);
        assert_eq!(f.motion(0, 900, &ctx), Outcome::Redraw);
        let end = f.pane.top;
        assert!(end > 0);
        f.release(&ctx);
        f.motion(0, 0, &ctx);
        assert_eq!(f.pane.top, end, "let go");
        let first = f.pane_layout(&ctx).sections[TASKS].links[0].target;
        assert!(f.reveal_task(first, &ctx));
    }

    #[test]
    fn tab_walks_the_task_pane_from_the_list_and_enter_runs_a_link() {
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
        assert!(greyed(&mut f), "the list greys while the pane holds the keyboard");
        let title = f.pane.sections[DETAILS].title.clone();
        let shown = format!("Collapse {title}");
        assert_eq!(focused(&f), (Role::DisclosureTriangle, Some(shown)));
        f.key(&key(keysym::TAB), &s, &ctx);
        assert_eq!(f.pane.focus, None, "Tab past the last stop gives the list back");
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
        assert_eq!(f.key(&key(keysym::RETURN), &s, &ctx), Outcome::Do(Cmd::Pause("Inkjet".into())));
        assert!(f.popup.is_none());
        let (_, r) = f.layout(&ctx);
        f.press(one(r.x + 40, r.bottom() - 20), BTN_RIGHT, &s, &ctx);
        f.key(&key(keysym::DOWN), &s, &ctx);
        assert_eq!(f.key(&key(keysym::RETURN), &s, &ctx), Outcome::Add);
    }

    #[test]
    fn the_context_menu_shields_the_rows_that_ask_and_reads_the_shield_out() {
        let ctx = ctx();
        let s = snap();
        let mut f = folder(None);
        f.shield(cups::Prompts { any: true, set_default: true, cancel_all: false }, &s);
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
        assert_eq!(shielded(&f), ["Set as Default Printer", "Resume Printing", "Delete", "Rename"]);
        f.key(&key(keysym::ESCAPE), &s, &ctx);
        let (_, r) = f.layout(&ctx);
        f.press(one(r.x + 40, r.bottom() - 20), BTN_RIGHT, &s, &ctx);
        assert_eq!(shielded(&f), ["Add Printer"]);
    }

    #[test]
    fn the_window_hands_a_press_in_the_name_box_to_the_box() {
        use repriseapp::{App, Event, MAIN};
        let (mut ctx, snapshot) = (ctx(), snap());
        let mut app = crate::PrintersApp { folder: folder(None), snapshot, ..Default::default() };
        app.event(MAIN, Event::Blink, &mut ctx);
        app.folder.list.begin_rename(0, "Name");
        let (_, list_r) = app.folder.layout(&ctx);
        let lay = app.folder.list.layout(list_r, &ctx);
        let view = &app.folder.list.view;
        let b = view.edit_rect(&lay, 0, &ctx.text, ctx.theme.fonts.size_px);
        let (x, y) = (b.x + 2, b.y + b.height / 2);
        let mods = Default::default();
        let press = PointerInput::Press { x, y, button: BTN_LEFT, time: 0, mods };
        assert!(app.event(MAIN, Event::Pointer(press), &mut ctx).redraw);
        let ed = app.folder.list.view.edit.as_ref().map(|(_, ed)| ed.selection());
        assert_eq!(ed, Some(0..0));
    }

    #[test]
    fn the_name_edit_takes_ctrl_c_x_v_offers_a_pick_and_pastes_a_middle_press_at_the_press() {
        use reprisekit::textedit::EditKey;
        let (ctx, s) = (ctx(), snap());
        let mut f = folder(None);
        let (x, y) = row_point(&f, &ctx, 0);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(f.key(&key(keysym::F2), &s, &ctx), Outcome::Redraw);
        let ctrl = |ch| KeyInput::for_tests(ch as u32, repriseapp::Mods::CTRL);
        fn edit(f: &mut Folder) -> &mut TextEdit {
            &mut f.list.view.edit.as_mut().unwrap().1
        }
        edit(&mut f).set_selection(0, 3);
        assert_eq!(f.clipboard(&ctrl('c'), &ctx).copy.as_deref(), Some("Ink"));
        assert_eq!(f.clipboard(&ctrl('x'), &ctx).copy.as_deref(), Some("Ink"));
        assert!(f.clipboard(&ctrl('v'), &ctx).paste);
        assert_eq!(f.paste("Laser\nmore", &s), Outcome::Redraw);
        assert_eq!(edit(&mut f).text(), "Laserjet");

        edit(&mut f).key(EditKey::Home { select: false });
        edit(&mut f).key(EditKey::Right { select: true, word: false });
        f.key_up(&key(keysym::SHIFT_L));
        let offered = repriseapp::keys::take_clipboard_for_tests().copy_primary;
        assert_eq!(offered.as_deref(), Some("L"));
        f.key_up(&KeyInput::for_tests(keysym::SHIFT_L, repriseapp::Mods::default()));
        assert_eq!(
            repriseapp::keys::take_clipboard_for_tests().copy_primary,
            None,
            "a pick is offered once"
        );

        let (_, list_r) = f.layout(&ctx);
        let lay = f.list.layout(list_r, &ctx);
        let box_r = f.list.view.edit_rect(&lay, 0, &ctx.text, ctx.theme.fonts.size_px);
        let middle = PointerInput::Press {
            x: box_r.x + 2,
            y: box_r.y + box_r.height / 2,
            button: BTN_MIDDLE,
            time: 0,
            mods: Default::default(),
        };
        assert_eq!(f.rename_pointer(&middle, &ctx), Some(Outcome::Redraw));
        assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
        assert_eq!(f.paste("My ", &s), Outcome::Redraw);
        assert_eq!(edit(&mut f).text(), "My Laserjet");

        f.rename_pointer(&middle, &ctx);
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
        assert_eq!(f.key(&key(keysym::DELETE), &s, &ctx), Outcome::Delete("Inkjet".into()));
    }

    #[test]
    fn keys_open_delete_and_rename() {
        let ctx = ctx();
        let s = snap();
        let mut f = folder(None);
        assert_eq!(f.key(&key(keysym::DOWN), &s, &ctx), Outcome::Redraw);
        assert_eq!(f.key(&key(keysym::RETURN), &s, &ctx), Outcome::Open("Inkjet".into()));
        assert_eq!(f.key(&key(keysym::DELETE), &s, &ctx), Outcome::Delete("Inkjet".into()));
        let mut alt = key(keysym::RETURN);
        alt.mods.alt = true;
        assert_eq!(f.key(&alt, &s, &ctx), Outcome::Properties("Inkjet".into()));
        assert_eq!(f.key(&key(keysym::F2), &s, &ctx), Outcome::Redraw);
        if let Some((_, ed)) = f.list.view.edit.as_mut() {
            *ed = TextEdit::new("Front Desk", false);
        }
        assert_eq!(
            f.key(&key(keysym::RETURN), &s, &ctx),
            Outcome::Rename { old: "Inkjet".into(), new: "Front_Desk".into() }
        );
        assert!(!f.editing());
        f.key(&key(keysym::F2), &s, &ctx);
        f.list.view.edit = Some((0, TextEdit::new("Desk@Front", false)));
        assert!(matches!(f.key(&key(keysym::RETURN), &s, &ctx), Outcome::BadName(_)));
        let kept = f.list.view.edit.as_ref().map(|(i, ed)| (*i, ed.text()));
        assert_eq!(kept, Some((0, "Desk@Front")), "the refused name can be corrected");
        assert_eq!(f.key(&key(keysym::ESCAPE), &s, &ctx), Outcome::Redraw);
        assert!(!f.editing());
    }

    #[test]
    fn names_are_checked_before_a_rename() {
        let s = snap();
        assert_eq!(check_name("Inkjet", "Inkjet", &s), Ok(None));
        assert_eq!(check_name("Inkjet", "  ", &s), Ok(None));
        assert_eq!(check_name("Inkjet", "Big Office", &s), Ok(Some("Big_Office".into())));
        for bad in ["a/b", "a@b", "a\\b", "a?b", "a'b", "a\"b", "a#b", "a\u{7f}b", "a\nb"] {
            assert_eq!(
                check_name("Inkjet", bad, &s),
                Err("A printer name cannot contain any of these characters: / \\ # ? ' \" @".into()),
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
        assert_eq!(
            check_name("Inkjet", "-x", &s),
            Err("A printer name cannot start with a hyphen.".into())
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
                Body::Links(rows) => {
                    (rows.iter().filter(|r| r.shield)).map(|r| r.text.clone()).collect()
                }
                other => panic!("{other:?}"),
            }
        };
        assert!(shielded(&f).is_empty(), "no shield until asked");
        let pkexec = cups::Prompts { any: true, set_default: false, cancel_all: true };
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
        let helper = cups::Prompts { any: true, set_default: true, cancel_all: false };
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
    fn details_say_why_no_printing_service_answers() {
        let late = cups::Error::NoAnswer("The printing service did not answer in time.".into());
        for (unread, why) in [
            (None, "Reading the list of printers..."),
            (Some(cups::Error::NotRunning), "The printing service (CUPS) is not running"),
            (Some(late), "The printing service did not answer in time."),
            (
                Some(cups::Error::Encrypted),
                "This print server wants an encrypted connection, which Reprise does not have.",
            ),
        ] {
            let mut f = Folder::new();
            f.refresh(&Snapshot { unread, ..Snapshot::default() }, None);
            assert_eq!(task_texts(&f), [("Add a printer".to_string(), false)]);
            match &f.pane.sections[DETAILS].body {
                Body::Lines(l) => assert_eq!(l[0].0, why),
                other => panic!("{other:?}"),
            }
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
        let groups: Vec<(String, usize)> =
            (f.list.view.groups.iter()).map(|g| (g.title.clone(), g.first)).collect();
        assert_eq!(
            groups,
            [("Printers".into(), 0), ("Scanners".into(), 2)],
            "two printers, then the scanner"
        );
        assert_eq!(
            f.list.view.rows[2].cells,
            ["frontend-tester", "", "", "virtual device", "", "frontend-tester"]
        );
        let (_, r) = f.layout(&ctx);
        let lay = f.list.layout(r, &ctx);
        let (x, y) =
            (lay.body.x + 20, lay.body.y + 2 * lay.group_h() + 2 * lay.row_h() + lay.row_h() / 2);
        let at = |time| ctx.theme.metrics.click(x, y, time);
        assert_eq!(f.press(at(1000), BTN_LEFT, &s, &ctx), Outcome::Redraw);
        assert_eq!(f.selected_name(), None, "a scanner is no printer");
        assert_eq!(
            task_texts(&f),
            [("Add a printer".into(), true), ("View scanner properties".into(), true)]
        );
        assert_eq!(
            f.press(at(1100), BTN_LEFT, &s, &ctx),
            Outcome::Scanner("test:0".into()),
            "a double click shows its properties"
        );
        assert_eq!(f.key(&key(keysym::RETURN), &s, &ctx), Outcome::Scanner("test:0".into()));
        assert_eq!(f.key(&key(keysym::DELETE), &s, &ctx), Outcome::None);
        f.refresh(&s, None);
        assert_eq!(f.selected_scanner().map(|d| d.name.as_str()), Some("test:0"));
    }

    #[test]
    fn two_scanners_of_one_model_are_listed_with_their_device_names() {
        let (s, mut f) = (snap(), folder(None));
        let mut two = scanners();
        two.push(Device { name: "test:1".into(), ..two[0].clone() });
        f.set_scanners(two, &s);
        let names: Vec<&str> =
            (f.list.view.rows[2..].iter()).map(|r| r.cells[0].as_str()).collect();
        assert_eq!(names, ["frontend-tester (test:0)", "frontend-tester (test:1)"]);
        assert_eq!(f.scanner_label(f.scanner("test:1").unwrap()), "frontend-tester (test:1)");
    }

    #[test]
    fn a_scanner_s_details_name_what_sane_gives() {
        let mut d = scanners().remove(0);
        assert_eq!(
            scanner_details(&d),
            ["Model: frontend-tester", "Type: virtual device", "Device: test:0"],
            "SANE's Noname is no manufacturer"
        );
        d.vendor = "Acme".into();
        assert_eq!(scanner_details(&d)[0], "Manufacturer: Acme");
        d.vendor.clear();
        d.kind = " ".into();
        assert_eq!(scanner_details(&d), ["Model: frontend-tester", "Device: test:0"]);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_folder() {
        let ctx = ctx();
        let mut icon = Canvas::new(16, 16);
        icon.fill_rect(Rect::new(1, 4, 14, 8), ctx.theme.colors.button_shadow);
        let mut f = folder(Some(&icon));
        f.list.view.selection.set_only(Some(1));
        f.set_details(&snap());
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        f.draw(&mut c, &ctx);
        reprisekit::raster::write_preview(&c, "printers-folder.png");
    }
}
