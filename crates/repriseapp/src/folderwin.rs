//! The window of a folder that a program fills, as Printers: a task pane beside a Details list, or
//! under a look whose frame's glass runs under the client's top the nav row, the command bar, the
//! list and the details pane. The program holds the [`Parts`] and says through [`FolderWin`] what
//! its rows are and do.

use crate::cmdbar::{self, Bar};
use crate::ctxmenu::{Popup, Step};
use crate::detailslist::{List, Press};
use crate::navrow::panel::{self, Opened};
use crate::navrow::{self as nav, Nav};
use crate::{BTN_LEFT, BTN_RIGHT, Ctx, Event, KeyInput, PointerInput, Reply};
use reprisekit::access::{self, ROOT, Tree};
use reprisekit::controls::commandbar::{self, Drop, Item};
use reprisekit::controls::detailspane::{self, DetailsPane};
use reprisekit::controls::listview::{Column, IconRows};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::navrow;
use reprisekit::controls::taskpane::{self, Section, TaskPane};
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::Align;
use reprisekit::textedit::keysym;
use reprisekit::theme::Theme;
use std::ffi::OsString;
use std::ops::DerefMut;
use std::time::Instant;

const PANE_W: i32 = 200;
pub const LIST_X: i32 = 210;
const LIST_Y: i32 = 1;

/// A command's id is its index in [`Shell`]'s acts.
const ORGANIZE: u32 = 0;

pub trait Outcome: Clone + PartialEq {
    const NONE: Self;
    const REDRAW: Self;
    /// Read the rows again.
    const REFRESH: Self;
    const SPAWN: fn(Vec<OsString>) -> Self;
    /// Text typed into the address that names nothing.
    const NOT_FOUND: fn(String) -> Self;
}

fn redraw<O: Outcome>(changed: bool) -> O {
    if changed { O::REDRAW } else { O::NONE }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    Nav,
    Commands,
    #[default]
    List,
}

pub struct ShellLayout {
    pub nav: navrow::Layout,
    pub command: Rect,
    pub list: Rect,
    pub details: Rect,
}

pub struct Shell<O> {
    pub nav: Nav,
    pub cmdbar: Bar,
    /// What each command does, by id.
    acts: Vec<Option<O>>,
    pub details: DetailsPane,
    /// Never the nav row: the part with the keyboard while that has none ([`Parts::part`]).
    pub focus: Part,
    /// The look took the shell layout at the last event or draw.
    on: bool,
}

pub struct Parts<O> {
    pub pane: TaskPane,
    pub list: List<IconRows>,
    pub popup: Option<Popup<O>>,
    /// The row an open menu acts on, by its key.
    popup_for: Option<String>,
    pub shell: Shell<O>,
}

fn is_shell(theme: &Theme) -> bool {
    reprisekit::look::client_glass(theme, true).is_some()
}

impl<O: Outcome> Parts<O> {
    /// `me` is the program's desktop entry.
    pub fn new(me: &str, sections: Vec<Section>, columns: Vec<Column>) -> Parts<O> {
        let mut nav = Nav::default();
        panel::set_place(&mut nav, me);
        Parts {
            pane: TaskPane { sections, ..Default::default() },
            list: List::new(columns),
            popup: None,
            popup_for: None,
            shell: Shell {
                nav,
                cmdbar: Bar::default(),
                acts: Vec::new(),
                details: DetailsPane::default(),
                focus: Part::List,
                on: false,
            },
        }
    }

    pub fn shell_layout(&self, ctx: &Ctx) -> Option<ShellLayout> {
        if !is_shell(&ctx.theme) {
            return None;
        }
        let cm = ctx.theme.controls();
        let (w, h) = (ctx.size.0.max(1), ctx.size.1.max(1));
        let nav = self.shell.nav.layout(ctx);
        let top = nav.row.bottom() + cm.rebar.closing;
        let command = Rect::new(0, top, w, cmdbar::height(&ctx.theme));
        let dh = detailspane::height(cm.text).min((h - command.bottom()).max(0));
        let details = Rect::new(0, h - dh, w, dh);
        let list = Rect::new(0, command.bottom(), w, (details.y - command.bottom()).max(1));
        Some(ShellLayout { nav, command, list, details })
    }

    pub fn cmdbar_layout(&self, r: Rect, ctx: &Ctx) -> commandbar::Layout {
        self.shell.cmdbar.layout(r, &ctx.theme, &ctx.text)
    }

    /// The task pane and the list. The pane widens with the text, and is empty under the shell
    /// layout.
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

    pub fn pane_layout(&self, ctx: &Ctx) -> taskpane::Layout {
        let (r, _) = self.layout(ctx);
        let px = ctx.theme.fonts.size_px;
        taskpane::layout(&self.pane, &ctx.text, px, r, &ctx.theme.controls())
    }

    /// The command bar's Organize under `organize`, then each command's label, whether it asks for
    /// a password and what it does; one that does nothing greys.
    pub fn set_commands(
        &mut self,
        organize: Option<String>,
        commands: impl Iterator<Item = (String, bool, Option<O>)>,
    ) {
        let mut acts = vec![None];
        let organize = organize.map(|l| (l, Item::new("", ORGANIZE).drop(Drop::Menu)));
        let mut items = Vec::from_iter(organize);
        for (label, shield, act) in commands {
            let item = Item::new("", acts.len() as u32).enabled(act.is_some()).shield(shield);
            items.push((label, item));
            acts.push(act);
        }
        if self.shell.acts != acts {
            self.shell.cmdbar.bar.pressed = None;
        }
        self.shell.acts = acts;
        self.shell.cmdbar.set_items(items);
    }

    /// After a refresh: a menu whose row is not `listed` any more closes.
    pub fn close_stale_menu(&mut self, listed: impl Fn(&str) -> bool) {
        if self.popup_for.as_deref().is_some_and(|key| !listed(key)) {
            self.popup = None;
            self.menus_closed();
        }
    }

    /// The popup a command, a chevron or « opened is gone.
    fn menus_closed(&mut self) {
        self.shell.nav.menu_closed();
        self.shell.cmdbar.menu_closed();
        if self.popup.is_none() {
            self.popup_for = None;
        }
    }

    fn open_rows(&mut self, rows: Vec<(MenuItem, Option<O>)>, under: Rect, ctx: &Ctx) -> O {
        self.popup = Popup::open(rows, under.x, under.bottom(), ctx, false);
        if self.popup.is_none() {
            self.menus_closed();
        }
        O::REDRAW
    }

    /// The keyboard goes to the list.
    pub fn focus_list(&mut self) {
        self.shell.focus = Part::List;
        self.shell.cmdbar.blur();
    }

    /// `from` had the keyboard before the nav row saw the key.
    fn tab(&mut self, from: Part, back: bool, cl: &commandbar::Layout) {
        let sh = &mut self.shell;
        let next = match (from, back) {
            (Part::Nav, false) | (Part::List, true) => Part::Commands,
            (Part::Commands, false) | (Part::Nav, true) => Part::List,
            (Part::List, false) | (Part::Commands, true) => Part::Nav,
        };
        sh.nav.blur();
        sh.cmdbar.blur();
        sh.focus = match next {
            Part::Nav => {
                sh.nav.tab(back);
                Part::List
            }
            Part::Commands if sh.cmdbar.take_focus(cl, back) => Part::Commands,
            Part::Commands if back => {
                sh.nav.tab(true);
                Part::List
            }
            _ => Part::List,
        };
    }

    pub fn part(&self) -> Part {
        match self.shell.nav.focus() {
            Some(_) => Part::Nav,
            None => self.shell.focus,
        }
    }

    pub fn editing(&self) -> bool {
        self.list.view.edit.is_some()
    }

    pub fn blinks(&self) -> bool {
        self.editing() || (self.shell.on && self.shell.nav.blinks())
    }

    /// The open name edit's, else the nav row field's under the shell layout with no menu open.
    pub fn clipboard(&mut self, k: &KeyInput, ctx: &Ctx) -> Reply {
        if let Some(clip) = self.list.rename_clipboard(k) {
            return clip;
        }
        match self.popup.is_none() && is_shell(&ctx.theme) {
            true => self.shell.nav.clipboard(k),
            false => Reply::none(),
        }
    }

    /// A key let go: Shift's offers the nav row field's pick as the primary selection.
    pub fn key_up(&mut self, k: &KeyInput) {
        self.shell.nav.key_up(k);
        self.list.rename_key_up(k);
    }

    /// Ahead of the window's other parts: what the open name box takes.
    pub fn rename_pointer(&mut self, p: &PointerInput, ctx: &Ctx) -> Option<O> {
        let (_, list_r) = self.layout(ctx);
        self.list.rename_pointer(p, list_r, ctx).map(redraw)
    }

    pub fn motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> O {
        if let Some(p) = self.popup.as_mut() {
            return redraw(p.motion(x, y, ctx));
        }
        let (pane_r, list_r) = self.layout(ctx);
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        let lit = self.pane.motion(pane_r, (x, y), &ctx.text, px, &cm);
        let moved = !self.pane.bar.holding() && self.list.motion(x, y, list_r, ctx);
        redraw(lit || moved)
    }

    pub fn leave(&mut self, ctx: &Ctx) -> O {
        redraw(self.list.leave(ctx) | self.pane.leave())
    }

    pub fn release(&mut self, ctx: &Ctx) -> O {
        redraw(self.list.release(ctx).redraw | self.pane.release())
    }

    pub fn tick(&mut self, ctx: &Ctx) -> O {
        let (_, list_r) = self.layout(ctx);
        let lay = self.pane_layout(ctx);
        redraw(self.list.tick(list_r, ctx) | self.pane.tick(Instant::now(), &lay))
    }

    pub fn wheel(&mut self, rows: i32, ctx: &Ctx) -> O {
        let (_, list_r) = self.layout(ctx);
        redraw(self.list.wheel(rows, list_r, ctx).draws())
    }

    pub fn wheel_across(&mut self, cols: i32, ctx: &Ctx) -> O {
        let (_, list_r) = self.layout(ctx);
        redraw(self.list.wheel_across(cols, list_r, ctx))
    }

    /// A reader asked to see `node` in the task pane; true when the pane moved.
    pub fn reveal_task(&mut self, node: Rect, ctx: &Ctx) -> bool {
        let lay = self.pane_layout(ctx);
        self.pane.show(node, &lay)
    }
}

/// What a program says of its rows; the rest of the window follows from it.
pub trait FolderWin: DerefMut<Target = Parts<<Self as FolderWin>::Outcome>> {
    type Outcome: Outcome;
    type Snapshot;

    /// The program's desktop entry, its place in the nav row.
    const ME: &'static str;
    /// The list's node for a reader, called [`FolderWin::list_name`].
    const LIST: &'static str;
    fn list_name() -> String;

    /// Shows the rows that the search keeps; the selection and a rename box stay on their row.
    fn filter(&mut self, s: &Self::Snapshot);
    /// The task pane, the command bar and the details pane follow the selection.
    fn set_details(&mut self, s: &Self::Snapshot);
    /// What finds the row again after a refresh.
    fn key_at(&self, row: usize) -> Option<String>;
    /// The menu of a row, or of the list beside its rows; empty for none.
    fn menu(
        &self,
        row: Option<usize>,
        s: &Self::Snapshot,
    ) -> Vec<(MenuItem, Option<Self::Outcome>)>;
    fn organize(&self, s: &Self::Snapshot) -> Vec<(MenuItem, Option<Self::Outcome>)>;
    /// What link `i` of the task pane's `section` does.
    fn task(&self, section: usize, i: usize, s: &Self::Snapshot) -> Option<Self::Outcome>;
    /// A double click or Enter on the row.
    fn activate(&mut self, row: usize, s: &Self::Snapshot) -> Self::Outcome;
    /// A command, a link or a menu row was picked: the program opens a name's edit itself.
    fn act(&mut self, picked: Option<Self::Outcome>, s: &Self::Snapshot) -> Self::Outcome;
    fn commit_rename(&mut self, s: &Self::Snapshot) -> Self::Outcome;
    /// The keys that act on the selected row, past Enter and its menu's.
    fn row_key(&mut self, k: &KeyInput, s: &Self::Snapshot) -> Self::Outcome;
    /// Why the list has no rows, drawn over it under the shell layout, where no task pane tells.
    /// True is bold.
    fn down_lines(&self, _list: Rect, _ctx: &Ctx) -> Vec<(Rect, String, bool)> {
        Vec::new()
    }

    /// The window's caption leaves out its icon and title.
    fn bare_caption(theme: &Theme) -> bool {
        is_shell(theme)
    }

    /// The narrowest client the nav row stays whole in; `None` outside the shell layout.
    fn min_width(ctx: &Ctx) -> Option<i32> {
        is_shell(&ctx.theme).then(|| navrow::min_width(&ctx.theme.controls()))
    }

    /// The look may have changed whether it takes the shell layout: menus close, edits end and the
    /// search's filter goes. True on a change.
    fn follow_look(&mut self, s: &Self::Snapshot, ctx: &Ctx) -> bool {
        let on = is_shell(&ctx.theme);
        if on == self.shell.on {
            return false;
        }
        self.shell.on = on;
        self.popup = None;
        self.pane.focus = None;
        self.list.view.edit = None;
        self.menus_closed();
        let sh = &mut self.shell;
        sh.nav.blur();
        sh.cmdbar.blur();
        (sh.cmdbar.bar.hot, sh.cmdbar.bar.pressed) = (None, None);
        if !on {
            sh.focus = Part::List;
            if !sh.nav.row.search.text().is_empty() {
                sh.nav.row.search.clear();
                self.filter(s);
            }
        }
        true
    }

    fn open_menu(
        &mut self,
        row: Option<usize>,
        (x, y): (i32, i32),
        s: &Self::Snapshot,
        ctx: &Ctx,
        by_keyboard: bool,
    ) -> Self::Outcome {
        let rows = self.menu(row, s);
        self.popup_for = row.and_then(|i| self.key_at(i));
        self.popup = Popup::open(rows, x, y, ctx, by_keyboard);
        redraw(self.popup.is_some())
    }

    fn popup_step(&mut self, step: Step<Self::Outcome>, s: &Self::Snapshot) -> Self::Outcome {
        let picked = match step {
            Step::Chosen(picked) => picked,
            Step::Closed => None,
            Step::Redraw => return Self::Outcome::REDRAW,
            Step::None => return Self::Outcome::NONE,
        };
        self.popup = None;
        self.menus_closed();
        self.act(picked, s)
    }

    fn bar_out(&mut self, out: cmdbar::Out, s: &Self::Snapshot, ctx: &Ctx) -> Self::Outcome {
        let act = |w: &Self, id: u32| w.shell.acts.get(id as usize).cloned().flatten();
        let (rows, under) = match out {
            cmdbar::Out::None => return Self::Outcome::NONE,
            cmdbar::Out::Redraw => return Self::Outcome::REDRAW,
            cmdbar::Out::Run(id) => {
                let picked = act(self, id);
                return self.act(picked, s);
            }
            cmdbar::Out::Menu(_, under) => (self.organize(s), under),
            cmdbar::Out::More(under) => {
                let Some(sl) = self.shell_layout(ctx) else {
                    return Self::Outcome::NONE;
                };
                let folded = self.shell.cmdbar.folded(&self.cmdbar_layout(sl.command, ctx));
                (folded.into_iter().map(|(m, id)| (m, act(self, id))).collect(), under)
            }
        };
        self.popup_for = self.list.selected().and_then(|i| self.key_at(i));
        self.open_rows(rows, under, ctx)
    }

    fn nav_out(
        &mut self,
        out: nav::Out,
        l: &navrow::Layout,
        s: &Self::Snapshot,
        ctx: &Ctx,
    ) -> Self::Outcome {
        match out {
            nav::Out::None => return Self::Outcome::NONE,
            nav::Out::Crumb(i) => {
                return panel::crumb(Self::ME, i)
                    .map_or(Self::Outcome::REDRAW, Self::Outcome::SPAWN);
            }
            nav::Out::Go(t) => match panel::go(Self::ME, t) {
                Opened::Spawn(argv) => return Self::Outcome::SPAWN(argv),
                Opened::NotFound(t) => return Self::Outcome::NOT_FOUND(t),
                Opened::Nothing => {}
            },
            nav::Out::Search => self.filter(s),
            nav::Out::Leave => self.shell.focus = Part::List,
            nav::Out::Menu(m, under) => {
                let rows = panel::menu(Self::ME, m, self.shell.nav.folded(l, ctx));
                let rows = rows.into_iter().map(|(m, argv)| (m, argv.map(Self::Outcome::SPAWN)));
                self.popup_for = None;
                return self.open_rows(rows.collect(), under, ctx);
            }
            nav::Out::Refresh => return Self::Outcome::REFRESH,
            nav::Out::Back | nav::Out::Forward | nav::Out::Redraw => {}
        }
        Self::Outcome::REDRAW
    }

    /// Ahead of the list: takes the nav row's and the command bar's presses, and the releases
    /// ending a hold there. `None` with whether they relit for the rest.
    fn shell_pointer(
        &mut self,
        p: &PointerInput,
        s: &Self::Snapshot,
        ctx: &Ctx,
    ) -> (Option<Self::Outcome>, bool) {
        let Some(sl) = self.shell_layout(ctx) else {
            return (None, false);
        };
        if self.popup.is_some() {
            return (None, false);
        }
        let on_list = matches!(*p, PointerInput::Press { x, y, .. } if sl.list.contains(x, y));
        if matches!(p, PointerInput::Press { .. }) && self.editing() && !on_list {
            let out = self.commit_rename(s);
            if out != Self::Outcome::REDRAW {
                return (Some(out), false);
            }
        }
        let (out, lit) = self.shell.nav.pointer(p, &sl.nav, ctx);
        if let Some(out) = out {
            if self.shell.nav.focus().is_some() {
                self.focus_list();
            }
            return (Some(self.nav_out(out, &sl.nav, s, ctx)), false);
        }
        let cl = self.cmdbar_layout(sl.command, ctx);
        let (bar, relit) = self.shell.cmdbar.window_pointer(p, &cl);
        if let Some(out) = bar {
            return (Some(self.bar_out(out, s, ctx)), false);
        }
        if on_list {
            self.focus_list();
        }
        (None, lit || relit)
    }

    /// `None` for the list's keys.
    fn shell_key(&mut self, k: &KeyInput, s: &Self::Snapshot, ctx: &Ctx) -> Option<Self::Outcome> {
        let sl = self.shell_layout(ctx)?;
        let cl = self.cmdbar_layout(sl.command, ctx);
        let from = self.part();
        if let Some(out) = self.shell.nav.key(k) {
            if self.shell.nav.focus().is_some() {
                self.focus_list();
            }
            return Some(self.nav_out(out, &sl.nav, s, ctx));
        }
        if let Some(out) = self.shell.cmdbar.access_out(k, &cl) {
            return Some(self.bar_out(out, s, ctx));
        }
        let tab = matches!(k.sym, keysym::TAB | keysym::ISO_LEFT_TAB);
        if tab && !k.mods.ctrl && !k.mods.alt {
            let back = k.sym == keysym::ISO_LEFT_TAB || k.mods.shift;
            self.tab(from, back, &cl);
            return Some(Self::Outcome::REDRAW);
        }
        if self.part() != Part::Commands {
            return None;
        }
        let Some(out) = self.shell.cmdbar.key(k, &cl) else {
            return Some(Self::Outcome::NONE);
        };
        if !self.shell.cmdbar.focused() {
            self.shell.focus = Part::List;
        }
        Some(self.bar_out(out, s, ctx))
    }

    fn motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> Self::Outcome {
        self.deref_mut().motion(x, y, ctx)
    }

    /// For the name edit or the nav row's field, whichever asked.
    fn paste(&mut self, text: &str, s: &Self::Snapshot) -> Self::Outcome {
        if let Some(changed) = self.list.rename_paste(text, &[]) {
            return redraw(changed);
        }
        match self.shell.nav.paste(text) {
            Some(nav::Out::Search) => {
                self.filter(s);
                Self::Outcome::REDRAW
            }
            Some(nav::Out::Redraw) => Self::Outcome::REDRAW,
            _ => Self::Outcome::NONE,
        }
    }

    /// An open menu takes every press; one outside closes it and is eaten.
    fn press(&mut self, at: Click, button: u32, s: &Self::Snapshot, ctx: &Ctx) -> Self::Outcome {
        let (x, y) = (at.x, at.y);
        if let Some(p) = self.popup.as_mut() {
            let step = p.press(x, y, ctx);
            return self.popup_step(step, s);
        }
        let (pane_r, list_r) = self.layout(ctx);
        if self.editing() {
            let out = self.commit_rename(s);
            if out != Self::Outcome::REDRAW {
                return out;
            }
        }
        if list_r.contains(x, y) {
            self.pane.focus = None;
            let press = self.list.press(at, button, list_r, ctx);
            self.set_details(s);
            let row = match press {
                Press::Activate(i) => return self.activate(i, s),
                Press::Row(i) => Some(i),
                Press::Background => None,
                Press::Column(_) | Press::Redraw => return Self::Outcome::REDRAW,
                Press::None => return Self::Outcome::NONE,
            };
            if button == BTN_RIGHT {
                self.open_menu(row, (x, y), s, ctx, false);
            }
            return Self::Outcome::REDRAW;
        }
        if pane_r.contains(x, y) && button == BTN_LEFT {
            let lay = self.pane_layout(ctx);
            let hit = taskpane::hit(&lay, x, y);
            let ev = self.pane.click(hit, &lay);
            return self.pane_event(ev, s);
        }
        Self::Outcome::NONE
    }

    fn pane_event(&mut self, ev: taskpane::Event, s: &Self::Snapshot) -> Self::Outcome {
        match ev {
            taskpane::Event::Row(section, i) => {
                let picked = self.task(section, i, s);
                self.act(picked, s)
            }
            taskpane::Event::None => Self::Outcome::NONE,
            _ => Self::Outcome::REDRAW,
        }
    }

    /// Outside the shell layout, Tab and F6 trade the keyboard between the list and the task pane
    /// ([`TaskPane::tab_key`]). `None` for the list's keys.
    fn pane_key(&mut self, k: &KeyInput, s: &Self::Snapshot, ctx: &Ctx) -> Option<Self::Outcome> {
        if k.mods.ctrl || k.mods.alt || is_shell(&ctx.theme) {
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
        Some(self.pane_event(ev, s))
    }

    fn key(&mut self, k: &KeyInput, s: &Self::Snapshot, ctx: &Ctx) -> Self::Outcome {
        if let Some(p) = self.popup.as_mut() {
            let step = p.key(k, ctx);
            return self.popup_step(step, s);
        }
        if let Some((_, ed)) = self.list.view.edit.as_mut() {
            match k.sym {
                keysym::RETURN | keysym::KP_ENTER | keysym::TAB => return self.commit_rename(s),
                keysym::ESCAPE => self.list.view.edit = None,
                _ => {
                    if let Some(key) = k.edit.clone() {
                        ed.key(key);
                    }
                }
            }
            return Self::Outcome::REDRAW;
        }
        if let Some(out) = self.shell_key(k, s, ctx) {
            return out;
        }
        if self.part() != Part::List {
            return Self::Outcome::NONE;
        }
        if k.sym == keysym::F5 {
            return Self::Outcome::REFRESH;
        }
        if let Some(out) = self.pane_key(k, s, ctx) {
            return out;
        }
        if self.pane.focus.is_some() {
            return Self::Outcome::NONE;
        }
        let (_, list_r) = self.layout(ctx);
        if let Some(moved) = self.list.key(k, list_r, ctx) {
            self.set_details(s);
            return redraw(moved);
        }
        let row = self.list.selected();
        if k.sym == keysym::MENU || (k.sym == keysym::F10 && k.mods.shift) {
            let at = self.list.menu_anchor(&self.list.layout(list_r, ctx));
            return self.open_menu(row, at, s, ctx, true);
        }
        match row {
            Some(i) if k.is_enter() && !k.mods.alt => self.activate(i, s),
            _ => self.row_key(k, s),
        }
    }

    /// What `ev` did, and the clipboard half of a key. `None` for what a folder leaves to its
    /// program, as a close request.
    fn event(
        &mut self,
        ev: &Event,
        s: &Self::Snapshot,
        ctx: &Ctx,
    ) -> Option<(Self::Outcome, Reply)> {
        let mut with = Reply::none();
        if let Event::Pointer(p) = ev {
            if let Some(out) = self.rename_pointer(p, ctx) {
                return Some((out, with));
            }
            let (out, lit) = self.shell_pointer(p, s, ctx);
            if let Some(out) = out {
                return Some((out, with));
            }
            let click = matches!(p, PointerInput::Press { .. } | PointerInput::Release { .. });
            with.redraw = lit && !click;
        }
        let out = match *ev {
            Event::Key(ref k) => {
                with = self.clipboard(k, ctx);
                self.key(k, s, ctx)
            }
            Event::KeyUp(ref k) => {
                self.key_up(k);
                Self::Outcome::NONE
            }
            Event::Pasted(ref text) | Event::PastedPrimary(ref text) => self.paste(text, s),
            Event::Pointer(PointerInput::Press { x, y, button, time, .. }) => {
                self.press(ctx.theme.metrics.click(x, y, time), button, s, ctx)
            }
            Event::Pointer(PointerInput::Motion { x, y }) => self.motion(x, y, ctx),
            Event::Pointer(PointerInput::Release { .. }) => self.release(ctx),
            Event::Pointer(PointerInput::Leave) => self.leave(ctx),
            Event::Pointer(PointerInput::Scroll { rows, .. }) => self.wheel(rows, ctx),
            Event::Pointer(PointerInput::ScrollAcross { cols, .. }) => self.wheel_across(cols, ctx),
            Event::Pointer(PointerInput::Wheel { .. }) => Self::Outcome::NONE,
            Event::Tick => self.tick(ctx),
            Event::Blink if self.blinks() => Self::Outcome::REDRAW,
            _ => return None,
        };
        ctx.tick_while(self.pane.bar.ticking());
        Some((out, with))
    }

    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx) {
        let (pane_r, list_r) = self.layout(ctx);
        self.list.settle(list_r, ctx);
        let sl = self.shell_layout(ctx);
        // The selection greys while the keyboard is off the list or a command's menu is open.
        self.list.view.inactive = match sl {
            Some(_) => self.part() != Part::List || self.shell.cmdbar.menu_open(),
            None => self.pane.focus.is_some(),
        };
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        let (paint, cs) = (ctx.theme.paint(), &ctx.theme.colors);
        c.fill_rect(c.bounds(), cs.window);
        if let Some(sl) = sl {
            self.list.draw(c, list_r, ctx);
            for (r, line, bold) in self.down_lines(list_r, ctx) {
                ctx.text.draw(c, r, &line, bold, cs.window_text, Align::Left, px);
            }
            let sh = &self.shell;
            let dl = detailspane::layout(&sh.details, &ctx.text, px, sl.details, &cm);
            detailspane::draw(c, &ctx.text, &paint, &sh.details, &dl, px);
            sh.nav.draw(c, &sl.nav, ctx);
            let cl = self.cmdbar_layout(sl.command, ctx);
            sh.cmdbar.draw(c, &ctx.text, &ctx.theme, &cl);
            sh.nav.draw_lists(c, &sl.nav, ctx);
        } else {
            let pl = self.pane_layout(ctx);
            taskpane::draw(c, &ctx.text, &paint, &self.pane, &pl, px);
            let gap = Rect::new(pane_r.right(), pane_r.y, list_r.x - pane_r.right(), pane_r.height);
            taskpane::draw_gap(c, &paint, &pl, gap);
            self.list.draw(c, list_r, ctx);
        }
        if let Some(p) = &self.popup {
            p.draw(c, ctx);
        }
    }

    fn access(&self, tree: &mut Tree, ctx: &Ctx) {
        let (_, list_r) = self.layout(ctx);
        let (px, sh) = (ctx.theme.fonts.size_px, &self.shell);
        let sl = self.shell_layout(ctx);
        let part = match &sl {
            Some(sl) => {
                let nav = sh.nav.access(&sl.nav, tree, ROOT, ctx);
                let cl = self.cmdbar_layout(sl.command, ctx);
                let commands = sh.cmdbar.access(&cl, tree, ROOT);
                match self.part() {
                    Part::Nav => nav,
                    Part::Commands => commands,
                    Part::List => None,
                }
            }
            None => taskpane::access(&self.pane, &self.pane_layout(ctx), tree, ROOT),
        };
        let ll = self.list.layout(list_r, ctx);
        let name = Self::list_name();
        let view = &self.list.view;
        let row = view.access_editing(&ll, &ctx.text, px, tree, ROOT, Self::LIST, &name);
        if let Some(sl) = sl {
            for (i, (r, text, _)) in self.down_lines(list_r, ctx).into_iter().enumerate() {
                tree.push(ROOT, ("down", i), access::static_text(r, &text, true));
            }
            let cm = ctx.theme.controls();
            let dl = detailspane::layout(&sh.details, &ctx.text, px, sl.details, &cm);
            detailspane::access(&sh.details, &dl, tree, ROOT);
        }
        let popup = self.popup.as_ref().map(|p| p.access(tree, ROOT));
        tree.set_focus(popup.or(part).unwrap_or(row));
    }
}
