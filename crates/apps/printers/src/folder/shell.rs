//! The folder under a look whose frame's glass runs under the client's top: the nav row with
//! the Control Panel crumbs and the search, the command bar with the selection's commands, the
//! list, and the details pane at the foot. The task pane is left out.
//!
//! The search keeps the printers whose name holds its text, without case, as it is typed. The
//! command bar holds Organize (Rename, Delete and Properties), Add a printer, then the selected
//! printer's tasks as the task pane shows them. With CUPS down it holds Add a printer alone,
//! greyed, and the list says why.

use super::*;
use repriseapp::PointerInput;
use repriseapp::cmdbar::{self, Bar};
use repriseapp::navrow::{self as nav, Nav, panel};
use reprisekit::controls::commandbar::{Drop, Item};
use reprisekit::controls::detailspane::{self, DetailsPane, Facts};
use reprisekit::controls::navrow;
use reprisekit::controls::shellview;
use reprisekit::text::{Align, Cut};

/// The desktop entry the crumbs name.
pub const ME: &str = "reprise-printers.desktop";

/// The part of the window with the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    Nav,
    Commands,
    #[default]
    List,
}

/// The command bar's commands, each id its index in [`Shell`]'s acts; Organize's is 0.
const ORGANIZE: u32 = 0;

const DOWN_PAD: i32 = 8;
const DOWN_LINE_H: i32 = 15;

pub fn is_shell(theme: &reprisekit::theme::Theme) -> bool {
    reprisekit::look::client_glass(theme, true).is_some()
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShellLayout {
    pub nav: navrow::Layout,
    pub command: Rect,
    pub list: Rect,
    pub details: Rect,
}

/// What the shell layout adds to the folder.
#[derive(Default)]
pub struct Shell {
    pub nav: Nav,
    pub cmdbar: Bar,
    /// What each command does, by id.
    acts: Vec<Option<Act>>,
    pub details: DetailsPane,
    /// The command bar or the list: the part with the keyboard while the nav row has none
    /// ([`Folder::part`]).
    pub focus: Part,
    /// The look took the shell layout at the last event or draw.
    on: bool,
}

/// Add a printer, then the selected printer's tasks as the task pane lists them, less those
/// Organize holds.
fn commands(p: Option<&Printer>, s: &Snapshot) -> Vec<(String, bool, Option<Act>)> {
    let mut c = vec![(
        tr!("folder-cmd-add"),
        s.running,
        Some(Act::Out(Outcome::Add)),
    )];
    let Some(p) = p else {
        return c;
    };
    for (_, on, act) in actions(p, s, false) {
        let label = match &act {
            Some(Act::Out(Outcome::Open(_))) => tr!("folder-cmd-open"),
            Some(Act::Out(Outcome::SetDefault(_))) => tr!("folder-cmd-default"),
            Some(Act::Out(Outcome::Pause(_))) => tr!("folder-cmd-pause"),
            Some(Act::Out(Outcome::Resume(_))) => tr!("folder-cmd-resume"),
            Some(Act::Out(Outcome::CancelAll(_))) => tr!("folder-cmd-cancel-all"),
            Some(Act::Out(Outcome::Sharing(_))) => tr!("folder-cmd-share"),
            _ => continue,
        };
        c.push((label, on, act));
    }
    c
}

/// Organize's rows for the selected printer, greyed with none, shielded where `prompts` says
/// they ask.
fn organize(name: Option<&str>, prompts: cups::Prompts) -> Vec<(MenuItem, Option<Act>)> {
    let row = |label: String, act: Option<Act>| {
        let shield = asks_admin(&act, prompts);
        (item(&label, act.is_some()).shield(shield), act)
    };
    let out = |o: fn(String) -> Outcome| name.map(|n| Act::Out(o(n.to_string())));
    vec![
        row(tr!("folder-rename"), name.map(|_| Act::Rename)),
        row(tr!("folder-delete"), out(Outcome::Delete)),
        row(tr!("folder-properties"), out(Outcome::Properties)),
    ]
}

/// The details pane's facts for the selection, or for the folder.
fn facts(p: Option<&Printer>, s: &Snapshot, shown: usize, icon: Option<&Canvas>) -> Facts {
    let icon = icon.cloned();
    if !s.running {
        return Facts {
            icon,
            title: tr!("folder-cups-not-running"),
            ..Facts::default()
        };
    }
    let Some(p) = p else {
        return Facts {
            icon,
            title: tr!("folder-printers"),
            subtitle: tr!("folder-items", count = shown),
            rows: Vec::new(),
        };
    };
    let subtitle = match s.default.as_deref() == Some(p.name.as_str()) {
        true => tr!("folder-default-printer"),
        false => p.status_word(),
    };
    let docs = s.documents_of(&p.name).count();
    let mut rows = vec![
        (tr!("folder-fact-status"), p.status_word()),
        (tr!("folder-fact-documents"), docs.to_string()),
    ];
    if !p.make_model.is_empty() {
        rows.push((tr!("folder-fact-model"), p.make_model.clone()));
    }
    if !p.location.is_empty() {
        rows.push((tr!("folder-fact-location"), p.location.clone()));
    }
    Facts {
        icon,
        title: p.name.clone(),
        subtitle,
        rows,
    }
}

/// The details pane's facts for scanner `d`, listed as `label`: its kind under the name, then
/// what else SANE gives.
fn scanner_pane_facts(d: &Device, label: String, icon: Option<&Canvas>) -> Facts {
    let rows = (scanner_facts(d).into_iter())
        .filter_map(|(f, value)| {
            let name = match f {
                ScannerFact::Maker => tr!("folder-fact-maker"),
                ScannerFact::Model => tr!("folder-fact-model"),
                ScannerFact::Kind => return None,
                ScannerFact::Device => tr!("folder-fact-device"),
            };
            Some((name, value.to_string()))
        })
        .collect();
    Facts {
        icon: icon.cloned(),
        title: label,
        subtitle: d.kind.trim().to_string(),
        rows,
    }
}

impl Folder {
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
        let list = Rect::new(
            0,
            command.bottom(),
            w,
            (details.y - command.bottom()).max(1),
        );
        Some(ShellLayout {
            nav,
            command,
            list,
            details,
        })
    }

    fn cmdbar_layout(&self, r: Rect, ctx: &Ctx) -> reprisekit::controls::commandbar::Layout {
        self.shell.cmdbar.layout(r, &ctx.theme, &ctx.text)
    }

    /// The look changed whether it takes the shell layout: menus close, the edits end and the task
    /// pane lets go, the search's filter goes, and the keyboard stays where the new layout has its
    /// part. True on a change.
    pub fn follow_look(&mut self, s: &Snapshot, ctx: &Ctx) -> bool {
        let on = is_shell(&ctx.theme);
        if on == self.shell.on {
            return false;
        }
        self.shell.on = on;
        self.popup = None;
        self.popup_for = None;
        self.pane.focus = None;
        let sh = &mut self.shell;
        sh.nav.blur();
        sh.nav.menu_closed();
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

    /// The window's caption leaves out its icon and title.
    pub fn bare_caption(theme: &reprisekit::theme::Theme) -> bool {
        is_shell(theme)
    }

    /// The narrowest client the nav row stays whole in, under the shell layout.
    pub fn min_width(ctx: &Ctx) -> Option<i32> {
        is_shell(&ctx.theme).then(|| navrow::min_width(&ctx.theme.controls()))
    }

    /// The command bar and the details pane follow the selection.
    pub(super) fn sync_shell(&mut self, s: &Snapshot) {
        let p = self.selected(s);
        let small = (self.list.selected())
            .and_then(|i| self.list.view.rows.get(i))
            .and_then(|r| r.icon.as_deref());
        let f = match self.selected_scanner() {
            Some(d) => {
                let icon = self.scanner_pane_icon.as_ref().or(small);
                scanner_pane_facts(d, self.scanner_label(d), icon)
            }
            None => {
                let shown = self.names.len() + self.shown_scanners.len();
                let small = p.and(small);
                facts(p, s, shown, self.folder_icon.as_ref().or(small))
            }
        };
        self.shell.details.set(f);
        let mut acts = vec![None];
        let mut items = Vec::new();
        if s.running {
            let organize = Item::new("", ORGANIZE).drop(Drop::Menu);
            items.push((tr!("folder-cmd-organize"), organize));
        }
        let prompts = p.map_or(self.prompts, |p| self.prompts_for(&p.name, s));
        for (label, on, act) in commands(p, s) {
            let shield = asks_admin(&act, prompts);
            let item = Item::new("", acts.len() as u32).enabled(on).shield(shield);
            items.push((label, item));
            acts.push(act.filter(|_| on));
        }
        if self.shell.acts != acts {
            self.shell.cmdbar.bar.pressed = None;
        }
        self.shell.acts = acts;
        self.shell.cmdbar.set_items(items);
    }

    pub fn search_text(&self) -> &str {
        self.shell.nav.row.search.text()
    }

    fn bar_out(&mut self, out: cmdbar::Out, ctx: &Ctx) -> Outcome {
        match out {
            cmdbar::Out::None => Outcome::None,
            cmdbar::Out::Redraw => Outcome::Redraw,
            cmdbar::Out::Run(id) => {
                let act = self.shell.acts.get(id as usize).cloned().flatten();
                self.act(act)
            }
            cmdbar::Out::Menu(ORGANIZE, under) => {
                let name = self.selected_name().map(str::to_string);
                let rows = organize(name.as_deref(), self.prompts);
                self.popup_for = name;
                self.open_rows(rows, under, ctx)
            }
            cmdbar::Out::Menu(..) => Outcome::None,
            cmdbar::Out::More(under) => {
                let l = self
                    .shell_layout(ctx)
                    .map(|sl| self.cmdbar_layout(sl.command, ctx));
                let Some(l) = l else {
                    return Outcome::None;
                };
                let rows = (self.shell.cmdbar.folded(&l).into_iter())
                    .map(|(m, id)| {
                        let act = id.and_then(|id| self.shell.acts.get(id as usize).cloned());
                        (m, act.flatten())
                    })
                    .collect();
                self.popup_for = self.selected_name().map(str::to_string);
                self.open_rows(rows, under, ctx)
            }
        }
    }

    fn open_rows(&mut self, rows: Vec<(MenuItem, Option<Act>)>, under: Rect, ctx: &Ctx) -> Outcome {
        self.popup = Popup::open(rows, under.x, under.bottom(), ctx, false);
        if self.popup.is_none() {
            self.menus_closed();
        }
        Outcome::Redraw
    }

    /// The popup a command, a chevron or « opened is gone.
    pub(super) fn menus_closed(&mut self) {
        self.shell.nav.menu_closed();
        self.shell.cmdbar.menu_closed();
        if self.popup.is_none() {
            self.popup_for = None;
        }
    }

    fn nav_out(&mut self, out: nav::Out, l: &navrow::Layout, s: &Snapshot, ctx: &Ctx) -> Outcome {
        match out {
            nav::Out::None => Outcome::None,
            nav::Out::Go(t) => {
                let target = panel::Target::parse(&t).or_else(|| panel::typed(&t));
                match target.and_then(|t| t.argv(ME)) {
                    Some(argv) => Outcome::Spawn(argv),
                    None if panel::unknown(&t) => Outcome::NotFound(t),
                    None => Outcome::Redraw,
                }
            }
            nav::Out::Search => {
                self.filter(s);
                Outcome::Redraw
            }
            nav::Out::Leave => {
                self.shell.focus = Part::List;
                Outcome::Redraw
            }
            nav::Out::Menu(m, under) => {
                let rows = match m {
                    nav::Menu::Chevron(i) => panel::chevron(ME, i),
                    nav::Menu::Folded => self.shell.nav.folded(l, ctx),
                    nav::Menu::Recent => Vec::new(),
                };
                let rows = (rows.into_iter())
                    .map(|(m, t)| {
                        let argv = t.and_then(|t| panel::Target::parse(&t)?.argv(ME));
                        (m, argv.map(|a| Act::Out(Outcome::Spawn(a))))
                    })
                    .collect();
                self.popup_for = None;
                self.open_rows(rows, under, ctx)
            }
            nav::Out::Refresh => Outcome::Refresh,
            nav::Out::Back | nav::Out::Forward | nav::Out::Redraw => Outcome::Redraw,
        }
    }

    /// The pointer under the shell layout, ahead of the list: the nav row's and the command
    /// bar's presses and the releases ending a hold there are theirs, and a press off the list
    /// ends a rename first. `None` with whether they relit for the rest, which go on to the list.
    pub fn shell_pointer(
        &mut self,
        p: &PointerInput,
        s: &Snapshot,
        ctx: &Ctx,
    ) -> (Option<Outcome>, bool) {
        let Some(sl) = self.shell_layout(ctx) else {
            return (None, false);
        };
        if self.popup.is_some() {
            return (None, false);
        }
        if let PointerInput::Press { x, y, .. } = *p
            && self.editing()
            && !sl.list.contains(x, y)
        {
            let out = self.commit_rename(s);
            if out != Outcome::Redraw {
                return (Some(out), false);
            }
        }
        let (out, lit) = self.shell.nav.pointer(p, &sl.nav, ctx);
        if let Some(out) = out {
            if self.shell.nav.focus().is_some() {
                self.shell.focus = Part::List;
                self.shell.cmdbar.blur();
            }
            return (Some(self.nav_out(out, &sl.nav, s, ctx)), false);
        }
        let cl = self.cmdbar_layout(sl.command, ctx);
        let (bar, relit) = self.shell.cmdbar.window_pointer(p, &cl);
        if let Some(out) = bar {
            return (Some(self.bar_out(out, ctx)), false);
        }
        if let PointerInput::Press { x, y, .. } = *p
            && sl.list.contains(x, y)
        {
            self.shell.focus = Part::List;
            self.shell.cmdbar.blur();
        }
        (None, lit || relit)
    }

    /// A key under the shell layout ahead of the list's: the nav row's anywhere, the command
    /// bar's while it has the keyboard, and Tab across the nav row, the command bar and the
    /// list. `None` for the list's keys.
    pub fn shell_key(&mut self, k: &KeyInput, s: &Snapshot, ctx: &Ctx) -> Option<Outcome> {
        let sl = self.shell_layout(ctx)?;
        let cl = self.cmdbar_layout(sl.command, ctx);
        let from = self.part();
        if let Some(out) = self.shell.nav.key(k) {
            if self.shell.nav.focus().is_some() {
                self.shell.focus = Part::List;
                self.shell.cmdbar.blur();
            }
            return Some(self.nav_out(out, &sl.nav, s, ctx));
        }
        if let Some(out) = self.shell.cmdbar.access_out(k, &cl) {
            return Some(self.bar_out(out, ctx));
        }
        let tab = matches!(k.sym, keysym::TAB | keysym::ISO_LEFT_TAB);
        if tab && !k.mods.ctrl && !k.mods.alt {
            let back = k.sym == keysym::ISO_LEFT_TAB || k.mods.shift;
            self.tab(from, back, &cl);
            return Some(Outcome::Redraw);
        }
        if self.part() == Part::Commands {
            return Some(match self.shell.cmdbar.key(k, &cl) {
                Some(out) => {
                    if !self.shell.cmdbar.focused() {
                        self.shell.focus = Part::List;
                    }
                    self.bar_out(out, ctx)
                }
                None => Outcome::None,
            });
        }
        None
    }

    /// Tab from `from`, the part that had the keyboard before the nav row saw the key: the nav
    /// row, the command bar, the list, around.
    fn tab(&mut self, from: Part, back: bool, cl: &reprisekit::controls::commandbar::Layout) {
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

    /// The part with the keyboard: the nav row while one of its fields has it, else the command
    /// bar or the list.
    pub fn part(&self) -> Part {
        match self.shell.nav.focus() {
            Some(_) => Part::Nav,
            None => self.shell.focus,
        }
    }

    /// The clipboard half of a key: the open name edit's, else the nav row field's under the
    /// shell layout with no menu open.
    pub fn clipboard(&mut self, k: &KeyInput, ctx: &Ctx) -> repriseapp::Reply {
        if let Some(clip) = self.list.rename_clipboard(k) {
            return clip;
        }
        match self.popup.is_none() && is_shell(&ctx.theme) {
            true => self.shell.nav.clipboard(k),
            false => repriseapp::Reply::none(),
        }
    }

    /// A key let go: Shift's offers the nav row field's pick as the primary selection.
    pub fn key_up(&mut self, k: &KeyInput) {
        self.shell.nav.key_up(k);
        self.list.rename_key_up(k);
    }

    /// The clipboard's or primary selection's text for the name edit or the nav row's field its
    /// Ctrl+V or middle press asked for.
    pub fn paste(&mut self, text: &str, s: &Snapshot) -> Outcome {
        if let Some(changed) = self.list.rename_paste(text, &[]) {
            return if changed {
                Outcome::Redraw
            } else {
                Outcome::None
            };
        }
        match self.shell.nav.paste(text) {
            Some(nav::Out::Search) => {
                self.filter(s);
                Outcome::Redraw
            }
            Some(nav::Out::Redraw) => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    /// The window took or lost the keyboard; the caret blinks while the nav row has it.
    pub fn keyboard(&mut self, on: bool) {
        self.shell.nav.keyboard(on);
    }

    pub fn blinks(&self) -> bool {
        self.shell.on && self.shell.nav.blinks()
    }

    /// Keeps the printers whose name and the scanners whose label hold the search's text, the
    /// selection and a rename box on their printer while it stays. The scanners follow the
    /// printers, each kind under its group's header once there are scanners.
    pub(super) fn filter(&mut self, s: &Snapshot) {
        let keep = self.selected_name().map(str::to_string);
        let keep_scanner = self.selected_scanner().map(|d| d.name.clone());
        let edit = (self.list.view.edit.as_ref()).and_then(|(i, _)| self.names.get(*i).cloned());
        let want = self.search_text().to_lowercase();
        let shown: Vec<usize> = (0..self.all_names.len())
            .filter(|&i| want.is_empty() || self.all_names[i].to_lowercase().contains(&want))
            .collect();
        self.names = shown.iter().map(|&i| self.all_names[i].clone()).collect();
        let at = |name: Option<String>| name.and_then(|k| self.names.iter().position(|n| *n == k));
        let (sel, edit_at) = (at(keep), at(edit));
        self.shown_scanners = (self.scanners.iter())
            .filter(|d| want.is_empty() || self.scanner_label(d).to_lowercase().contains(&want))
            .cloned()
            .collect();
        let printers = self.names.len();
        let sel = sel.or_else(|| {
            let name = keep_scanner?;
            Some(printers + self.shown_scanners.iter().position(|d| d.name == name)?)
        });
        let icon = self
            .scanner_icon
            .as_ref()
            .map(|i| std::rc::Rc::new(i.clone()));
        let scanner_rows: Vec<listview::Row> = (self.shown_scanners.iter())
            .map(|d| listview::Row {
                icon: icon.clone(),
                cells: scanner_cells(d, &self.scanner_label(d)),
            })
            .collect();
        let view = &mut self.list.view;
        view.rows = shown.iter().map(|&i| self.all_cells[i].clone()).collect();
        view.rows.extend(scanner_rows);
        view.groups = match self.shown_scanners.len() {
            0 => Vec::new(),
            _ => [(printers > 0).then(|| (tr!("folder-group-printers"), 0))]
                .into_iter()
                .flatten()
                .chain([(tr!("folder-group-scanners"), printers)])
                .map(|(title, first)| listview::Group { title, first })
                .collect(),
        };
        let missed = s.running && !want.is_empty() && view.rows.is_empty();
        view.note = missed.then(shellview::no_match);
        view.selection.set_only(sel);
        view.top = view.top.min(view.rows.len().saturating_sub(1));
        match (edit_at, view.edit.as_mut()) {
            (Some(j), Some((i, _))) => *i = j,
            _ => view.edit = None,
        }
        self.set_pane(s);
    }

    /// The list's lines saying CUPS is down, each with its rect and whether it is bold.
    fn down_lines(&self, list: Rect, ctx: &Ctx) -> Vec<(Rect, Cut<'static>, bool)> {
        if self.running {
            return Vec::new();
        }
        let (u, px) = (ctx.theme.text, ctx.theme.fonts.size_px);
        let body = self.list.layout(list, ctx).body;
        let (pad, line_h) = (u.len(DOWN_PAD), u.len(DOWN_LINE_H));
        let w = (body.width - 2 * pad).max(1);
        let wrap = |t: String, bold| reprisekit::text::wrap_bold(&ctx.text, &t, w, px, bold);
        let head = wrap(tr!("folder-cups-not-running"), true)
            .into_iter()
            .map(|l| (l, true));
        let tail = wrap(tr!("folder-cups-install"), false)
            .into_iter()
            .map(|l| (l, false));
        let lines: Vec<(Cut, bool)> = head.collect();
        let gap = lines.len() + 1;
        (lines.into_iter().enumerate())
            .chain(tail.enumerate().map(|(i, l)| (gap + i, l)))
            .map(|(i, (text, bold))| {
                let r = Rect::new(body.x + pad, body.y + pad + i as i32 * line_h, w, line_h);
                (r, text, bold)
            })
            .collect()
    }

    pub(super) fn draw_shell(&self, c: &mut Canvas, sl: &ShellLayout, ctx: &Ctx) {
        let px = ctx.theme.fonts.size_px;
        let paint = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        let cs = &ctx.theme.colors;
        c.fill_rect(c.bounds(), cs.window);
        self.list.draw(c, sl.list, ctx);
        for (r, line, bold) in self.down_lines(sl.list, ctx) {
            let text = ctx.text.pinned(line.lang);
            text.draw(c, r, &line.text, bold, cs.window_text, Align::Left, px);
        }
        let cm = ctx.theme.controls();
        let dl = detailspane::layout(&self.shell.details, &ctx.text, px, sl.details, &cm);
        detailspane::draw(c, &ctx.text, &paint, &self.shell.details, &dl, px);
        self.shell.nav.draw(c, &sl.nav, ctx);
        let cl = self.cmdbar_layout(sl.command, ctx);
        self.shell.cmdbar.draw(c, &ctx.text, &ctx.theme, &cl);
        self.shell.nav.draw_lists(c, &sl.nav, ctx);
    }

    pub(super) fn access_shell(&self, tree: &mut Tree, sl: &ShellLayout, ctx: &Ctx) {
        let px = ctx.theme.fonts.size_px;
        let nav = self.shell.nav.access(&sl.nav, tree, ROOT, ctx);
        let cl = self.cmdbar_layout(sl.command, ctx);
        let commands = self.shell.cmdbar.access(&cl, tree, ROOT);
        let ll = self.list.layout(sl.list, ctx);
        let row = self.list.view.access_editing(
            &ll,
            &ctx.text,
            px,
            tree,
            ROOT,
            "printers",
            &tr!("folder-list"),
        );
        for (i, (r, text, _)) in self.down_lines(sl.list, ctx).into_iter().enumerate() {
            let node = reprisekit::access::static_text(r, &text.text, true);
            tree.push(ROOT, ("cups down", i), node);
        }
        let cm = ctx.theme.controls();
        let dl = detailspane::layout(&self.shell.details, &ctx.text, px, sl.details, &cm);
        detailspane::access(&self.shell.details, &dl, tree, ROOT);
        let popup = self.popup.as_ref().map(|p| p.access(tree, ROOT));
        let part = match self.part() {
            Part::Nav => nav,
            Part::Commands => commands,
            Part::List => None,
        };
        tree.set_focus(popup.or(part).unwrap_or(row));
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
