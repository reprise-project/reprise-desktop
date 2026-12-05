//! The Threads and the Files and network tabs: a sortable list filling each page, refilled from
//! the newest reading while its tab shows, with the selected row and the caret kept. The list is
//! a Tab stop between the tab strip and Close, and takes the keyboard on a press.

use std::cmp::Ordering;
use std::collections::HashMap;

use repriseapp::detailslist::List;
use repriseapp::keys::dialog_key;
use repriseapp::{BTN_LEFT, BTN_RIGHT, Ctx, Event, PointerInput};
use reprisekit::access::Tree;
use reprisekit::access::accesskit::NodeId;
use reprisekit::controls::form;
use reprisekit::controls::listview::{self, Column, Row};
use reprisekit::controls::propsheet;
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::tr;

use super::read::{FdKind, Got, OpenFile, Thread, printable};
use super::{Sheet, Tab, percent, state_text};
use crate::sample::share;
use crate::sockets::{Proto, socket_inode};

/// Where a list sits on its page, in the page's 100% coordinates.
pub(super) const LIST: Rect = Rect::new(15, 40, 331, 364);

/// A row of a list tab.
pub trait Line: Clone {
    /// The number that breaks ties: a thread's TID, a descriptor's number.
    fn id(&self) -> i32;
    /// Whether `other` is this row in another reading. A descriptor's number is reused once it
    /// is closed, so a descriptor is also its target.
    fn same(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
    fn cells(&self, words: &Words) -> Vec<String>;
    /// How column `col` orders two rows; the id breaks ties.
    fn order(&self, other: &Self, col: usize) -> Ordering;
}

/// The cell words, looked up once per sheet rather than once per row and reading.
pub struct Words {
    /// "0%" to "100%".
    percents: Vec<String>,
    states: Vec<(char, String)>,
    kinds: Vec<(FdKind, String)>,
}

impl Words {
    fn new() -> Words {
        let kinds = [
            (FdKind::File, "file"),
            (FdKind::Folder, "folder"),
            (FdKind::Device, "device"),
            (FdKind::Pipe, "pipe"),
            (FdKind::Socket, "socket"),
            (FdKind::Other, "other"),
        ];
        Words {
            percents: (0..=100).map(|p| percent(f64::from(p))).collect(),
            states: ("RSDTtZIPX?".chars()).map(|c| (c, state_text(c))).collect(),
            kinds: (kinds.into_iter())
                .map(|(k, w)| (k, tr!("details-fd-kind", kind = w)))
                .collect(),
        }
    }

    fn percent(&self, v: f64) -> String {
        let i = (v.round() as usize).min(self.percents.len() - 1);
        self.percents[i].clone()
    }

    fn state(&self, c: char) -> String {
        let found = self.states.iter().find(|(s, _)| *s == c);
        found
            .or(self.states.last())
            .map_or_else(String::new, |(_, w)| w.clone())
    }

    fn kind(&self, k: FdKind) -> String {
        let found = self.kinds.iter().find(|(s, _)| *s == k);
        found.map_or_else(String::new, |(_, w)| w.clone())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThreadLine {
    pub tid: i32,
    pub name: String,
    /// The name lowercased, which the Name column sorts by.
    folded: String,
    pub state: char,
    /// Its share of the machine since the last reading, in percent.
    pub cpu: f64,
}

impl Line for ThreadLine {
    fn id(&self) -> i32 {
        self.tid
    }

    fn cells(&self, words: &Words) -> Vec<String> {
        vec![
            self.name.clone(),
            self.tid.to_string(),
            words.percent(self.cpu),
            words.state(self.state),
        ]
    }

    fn order(&self, other: &Self, col: usize) -> Ordering {
        match col {
            0 => self.folded.cmp(&other.folded),
            2 => self.cpu.total_cmp(&other.cpu),
            3 => self.state.cmp(&other.state),
            _ => self.tid.cmp(&other.tid),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileLine {
    pub file: OpenFile,
    /// What the third column says of it ([`file_text`]).
    pub text: String,
}

/// What the Files and network tab says a descriptor refers to: a TCP or UDP socket's protocol,
/// local and remote address and state, another socket's inode, else its link.
pub fn file_text(f: &OpenFile) -> String {
    let Some(s) = &f.socket else {
        return match socket_inode(f.target.as_bytes()) {
            Some(inode) => tr!("details-socket-other", inode = inode),
            None => f.target.clone(),
        };
    };
    let local = printable(&s.local.to_string());
    let remote = printable(&s.remote.to_string());
    let state = || tr!("net-state", state = s.state.key());
    match (s.proto, s.remote.port() != 0) {
        (Proto::Tcp, true) => tr!(
            "details-socket-tcp",
            local = local,
            remote = remote,
            state = state()
        ),
        (Proto::Tcp, false) => tr!(
            "details-socket-tcp-unconnected",
            local = local,
            state = state()
        ),
        (Proto::Udp, true) => tr!("details-socket-udp", local = local, remote = remote),
        (Proto::Udp, false) => tr!("details-socket-udp-unconnected", local = local),
    }
}

impl Line for FileLine {
    fn id(&self) -> i32 {
        self.file.fd
    }

    fn same(&self, other: &Self) -> bool {
        self.file.fd == other.file.fd && self.file.target == other.file.target
    }

    fn cells(&self, words: &Words) -> Vec<String> {
        vec![
            self.file.fd.to_string(),
            words.kind(self.file.kind),
            self.text.clone(),
        ]
    }

    fn order(&self, other: &Self, col: usize) -> Ordering {
        match col {
            1 => self.file.kind.cmp(&other.file.kind),
            2 => self.text.cmp(&other.text),
            _ => self.file.fd.cmp(&other.file.fd),
        }
    }
}

/// A list tab's list and the rows it shows, in the order it shows them.
pub struct Table<T> {
    pub list: List,
    pub rows: Vec<T>,
    /// The column sorted by, and whether ascending.
    sort: (usize, bool),
    /// A reading's rows while the tab is hidden, shown once it opens.
    pending: Option<Got<Vec<T>>>,
}

impl<T: Line> Table<T> {
    /// An empty list sorted up by column `col`.
    fn new(columns: Vec<Column>, col: usize) -> Table<T> {
        let mut list = List::new(columns);
        list.view.frame = true;
        list.view.sorts = true;
        list.view.inactive = true;
        let sort = (col, true);
        list.view.sort = Some(sort);
        Table {
            list,
            rows: Vec::new(),
            sort,
            pending: None,
        }
    }

    /// Shows the rows [`Self::put`] left, sorted, with the selected row kept selected and the
    /// caret on its row; where `/proc` refused them the empty list says Access denied.
    fn show(&mut self, words: &Words) {
        let Some(rows) = self.pending.take() else {
            return;
        };
        self.list.view.note = matches!(rows, Got::Denied).then(|| tr!("details-denied"));
        let keep = self.kept();
        self.rows = match rows {
            Got::Value(rows) => rows,
            Got::Denied | Got::Absent => Vec::new(),
        };
        self.refill(keep, words);
    }

    /// A reading's rows, shown by the next [`Self::show`].
    fn put(&mut self, rows: Got<Vec<T>>) {
        self.pending = Some(rows);
    }

    /// The selected row, and the caret's row with its index.
    fn kept(&self) -> (Option<T>, Option<(usize, T)>) {
        let sel = &self.list.view.selection;
        let picked = self.list.selected().and_then(|i| self.rows.get(i)).cloned();
        let caret = (sel.focus).and_then(|i| Some((i, self.rows.get(i)?.clone())));
        (picked, caret)
    }

    fn refill(&mut self, (picked, caret): (Option<T>, Option<(usize, T)>), words: &Words) {
        let (col, ascending) = self.sort;
        self.rows.sort_by(|a, b| {
            let o = a.order(b, col).then(a.id().cmp(&b.id()));
            if ascending { o } else { o.reverse() }
        });
        self.list.view.rows = (self.rows.iter())
            .map(|r| Row {
                icon: None,
                cells: r.cells(words),
            })
            .collect();
        let find = |row: &T| self.rows.iter().position(|r| r.same(row));
        let at = picked.as_ref().and_then(find);
        // A caret whose row went stays where it was, on the row that took its place.
        let last = self.rows.len().checked_sub(1);
        let focus = caret.and_then(|(i, row)| find(&row).or(last.map(|l| i.min(l))));
        let sel = &mut self.list.view.selection;
        sel.set_only(at);
        sel.focus = focus.or(sel.focus);
        let view = &mut self.list.view;
        view.top = view.top.min(self.rows.len().saturating_sub(1));
    }

    /// A click on column `col`'s title: it sorts by it, a second click the other way.
    pub(super) fn sort_by(&mut self, col: usize, words: &Words) {
        let ascending = match self.sort {
            (old, asc) if old == col => !asc,
            _ => true,
        };
        self.sort = (col, ascending);
        self.list.view.sort = Some(self.sort);
        let keep = self.kept();
        self.refill(keep, words);
    }
}

/// The list tabs' state on a sheet.
pub struct Lists {
    pub threads: Table<ThreadLine>,
    pub files: Table<FileLine>,
    /// Whether the open page's list holds the keyboard.
    pub focused: bool,
    /// Each thread's clock ticks and every core's at the last reading, for its CPU share.
    ticks: HashMap<i32, u64>,
    cpu_total: Option<u64>,
    words: Words,
}

impl Lists {
    pub fn new() -> Lists {
        Lists {
            threads: Table::new(
                vec![
                    Column::new(&tr!("details-col-name"), 124),
                    Column {
                        right: true,
                        ..Column::new(&tr!("details-col-tid"), 60)
                    },
                    Column {
                        right: true,
                        ..Column::new(&tr!("details-col-cpu"), 55)
                    },
                    Column::new(&tr!("details-col-state"), 66),
                ],
                1,
            ),
            files: Table::new(
                vec![
                    Column {
                        right: true,
                        ..Column::new(&tr!("details-col-fd"), 50)
                    },
                    Column::new(&tr!("details-col-kind"), 65),
                    Column::new(&tr!("details-col-path"), 190),
                ],
                0,
            ),
            focused: false,
            ticks: HashMap::new(),
            cpu_total: None,
            words: Words::new(),
        }
    }

    /// The threads and descriptors of one reading, shown on `open`'s list now and on the other
    /// once its tab opens. A thread's CPU is its share of what every core counted since the last
    /// reading (`cpu_total` now), as the Processes page's.
    pub fn put(
        &mut self,
        threads: &Got<Vec<Thread>>,
        files: &Got<Vec<OpenFile>>,
        cpu_total: u64,
        open: Option<Tab>,
    ) {
        let machine = self.cpu_total.map_or(0, |t| cpu_total.saturating_sub(t));
        self.cpu_total = Some(cpu_total);
        let lines = match threads {
            Got::Value(ts) => Got::Value(
                (ts.iter())
                    .map(|t| ThreadLine {
                        tid: t.tid,
                        name: t.name.clone(),
                        folded: t.name.to_lowercase(),
                        state: t.state,
                        cpu: (self.ticks.get(&t.tid)).map_or(0.0, |&p| share(p, t.ticks, machine)),
                    })
                    .collect(),
            ),
            Got::Denied => Got::Denied,
            Got::Absent => Got::Absent,
        };
        self.ticks = match threads {
            Got::Value(ts) => ts.iter().map(|t| (t.tid, t.ticks)).collect(),
            _ => HashMap::new(),
        };
        self.threads.put(lines);
        // A reading taken while the tab was hidden has no sockets: keep the last ones known.
        let before = match &self.files.pending {
            Some(Got::Value(lines)) => lines.as_slice(),
            _ => self.files.rows.as_slice(),
        };
        let lines = match files {
            Got::Value(fs) => Got::Value(
                (fs.iter())
                    .map(|f| {
                        let mut file = f.clone();
                        if file.socket.is_none() {
                            let kept = before
                                .iter()
                                .find(|l| l.file.fd == f.fd && l.file.target == f.target);
                            file.socket = kept.and_then(|l| l.file.socket.clone());
                        }
                        FileLine {
                            text: file_text(&file),
                            file,
                        }
                    })
                    .collect(),
            ),
            Got::Denied => Got::Denied,
            Got::Absent => Got::Absent,
        };
        self.files.put(lines);
        self.show(open);
    }

    /// Shows the newest reading on `open`'s list, when it has one not shown yet.
    pub fn show(&mut self, open: Option<Tab>) {
        match open {
            Some(Tab::Threads) => self.threads.show(&self.words),
            Some(Tab::Files) => self.files.show(&self.words),
            _ => {}
        }
    }

    fn list_mut(&mut self, tab: Tab) -> &mut List {
        match tab {
            Tab::Files => &mut self.files.list,
            _ => &mut self.threads.list,
        }
    }

    fn list(&self, tab: Tab) -> &List {
        match tab {
            Tab::Files => &self.files.list,
            _ => &self.threads.list,
        }
    }

    pub(super) fn sort_by(&mut self, tab: Tab, col: usize) {
        match tab {
            Tab::Files => self.files.sort_by(col, &self.words),
            _ => self.threads.sort_by(col, &self.words),
        }
    }
}

/// What the open page's list made of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Took {
    /// The list took it; the sheet does not see it.
    Taken { redraw: bool },
    /// The sheet sees it too; `redraw` when the list moved or lit.
    Pass { redraw: bool },
}

const PASS: Took = Took::Pass { redraw: false };

impl Sheet {
    /// The open tab, when it is a list's.
    pub(super) fn list_tab(&self) -> Option<Tab> {
        let tab = Tab::ALL.get(self.sheet.tabs.open).copied()?;
        matches!(tab, Tab::Threads | Tab::Files).then_some(tab)
    }

    /// Shows the newest reading on the open tab's list; the host calls it after each event, which
    /// may have opened another tab.
    pub fn sync_lists(&mut self) {
        let tab = self.list_tab();
        self.lists.show(tab);
    }

    /// The open page's list's rect on the surface.
    fn list_rect(&self) -> Rect {
        self.sheet.on_page(LIST)
    }

    /// Give the lists the keyboard or take it away; given it, the list lands on its first row
    /// with nothing picked.
    fn focus_list(&mut self, on: bool) {
        let tab = self.list_tab();
        let l = &mut self.lists;
        l.focused = on && tab.is_some();
        for list in [&mut l.threads.list, &mut l.files.list] {
            list.view.focus_ring = false;
            list.view.inactive = true;
        }
        if let Some(tab) = tab.filter(|_| on) {
            let view = &mut l.list_mut(tab).view;
            view.inactive = false;
            view.selection.enter(view.rows.len());
            self.sheet.blur();
        }
    }

    /// An event on the sheet's window, as the open page's list sees it first.
    pub fn list_input(&mut self, ev: &Event, ctx: &Ctx) -> Took {
        let Some(tab) = self.list_tab() else {
            if self.lists.focused {
                self.focus_list(false);
            }
            return PASS;
        };
        let r = self.list_rect();
        match ev {
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: button @ (BTN_LEFT | BTN_RIGHT),
                time,
                ..
            }) => {
                if !r.contains(*x, *y) {
                    if self.lists.focused {
                        self.focus_list(false);
                    }
                    return PASS;
                }
                let at = ctx.theme.metrics.click(*x, *y, *time);
                self.lists.list_mut(tab).press(at, *button, r, ctx);
                self.focus_list(true);
                Took::Taken { redraw: true }
            }
            Event::Pointer(p @ (PointerInput::Motion { .. } | PointerInput::Leave)) => {
                let moved = self.lists.list_mut(tab).follow_pointer(p, r, ctx);
                Took::Pass {
                    redraw: moved.redraw,
                }
            }
            Event::Pointer(p @ PointerInput::Release { .. }) => {
                let released = self.lists.list_mut(tab).follow_pointer(p, r, ctx);
                if let Some(col) = released.column {
                    self.lists.sort_by(tab, col);
                }
                Took::Pass {
                    redraw: released.redraw || released.column.is_some(),
                }
            }
            Event::Pointer(PointerInput::Scroll { x, y, rows }) if r.contains(*x, *y) => {
                let moved = self.lists.list_mut(tab).wheel(*rows, r, ctx);
                Took::Taken { redraw: moved }
            }
            Event::Pointer(PointerInput::ScrollAcross { x, y, cols }) if r.contains(*x, *y) => {
                let moved = self.lists.list_mut(tab).wheel_across(*cols, r, ctx);
                Took::Taken { redraw: moved }
            }
            Event::Key(k) => {
                if propsheet::page_step(k.sym, k.mods.ctrl, k.mods.shift).is_some() {
                    self.focus_list(false);
                    return PASS;
                }
                if let Some(form::Key::Tab { back }) = dialog_key(k) {
                    return self.list_tab_key(back);
                }
                if !self.lists.focused {
                    return PASS;
                }
                match self.lists.list_mut(tab).key(k, r, ctx) {
                    Some(moved) => Took::Taken { redraw: moved },
                    None => PASS,
                }
            }
            _ => PASS,
        }
    }

    /// Tab on a list page: the list is the stop between the tab strip and Close.
    fn list_tab_key(&mut self, back: bool) -> Took {
        if self.lists.focused {
            self.focus_list(false);
            if back {
                self.sheet.focus_list();
            } else {
                self.sheet.open_mut().focus_edge(false);
            }
        } else if self.sheet.tabs.focused != back {
            // Off the strip forward, or back off the page's first stop.
            if self.sheet.tabs.focused || !self.sheet.open_mut().tab_no_wrap(true) {
                self.focus_list(true);
            }
        } else {
            return PASS;
        }
        Took::Taken { redraw: true }
    }

    /// Draws the open page's list, when it has one, over the page `p` drew.
    pub fn draw_list(&self, c: &mut Canvas, ctx: &Ctx, p: &Paint, px: u32) {
        let Some(tab) = self.list_tab() else {
            return;
        };
        let list = self.lists.list(tab);
        let r = self.list_rect();
        let lay = list.layout(r, ctx);
        let p = self.sheet.open().on_content(p);
        let lit = list.view.bars.lit();
        listview::draw(c, &ctx.text, &p, &list.view, &lay, lit, px);
    }

    /// Adds the open page's list's nodes under `panel`, named after its tab, and gives it the
    /// reader's focus while it holds the keyboard.
    pub fn access_list(&self, tree: &mut Tree, panel: NodeId, ctx: &Ctx) {
        let Some(tab) = self.list_tab() else {
            return;
        };
        let list = self.lists.list(tab);
        let r = self.list_rect();
        let lay = list.layout(r, ctx);
        let up = tree.group_holding(panel, r);
        let row = list.view.access(&lay, tree, up, "list");
        if let Some(n) = tree.get_mut(Tree::id_of(up, "list")) {
            n.set_label(tab.label());
        }
        if self.lists.focused {
            tree.set_focus(row);
        }
    }
}
