//! The folder under a look whose frame's glass runs under the client's top: the nav row with
//! the Control Panel crumbs and the search, the command bar with the selection's commands, the
//! list, and the details pane at the foot. The task pane is left out.
//!
//! The search keeps the rows whose name holds its text, without case, as it is typed. The
//! command bar holds Organize (Rename, Delete and Properties), then the selected row's commands
//! in its menu's order, or with nothing selected the folder's own tasks.

use super::*;
use repriseapp::PointerInput;
use repriseapp::cmdbar::{self, Bar};
use repriseapp::navrow::{self as nav, Nav, panel};
use reprisekit::controls::commandbar::{Drop, Item};
use reprisekit::controls::detailspane::{self, DetailsPane, Facts};
use reprisekit::controls::navrow;
use reprisekit::controls::shellview;

/// The desktop entry the crumbs name.
pub const ME: &str = "reprise-network.desktop";

/// The details pane's icons for a wired device, a wireless one and a VPN.
pub const BIG_ICONS: [&str; 3] = ["network-wired", "network-wireless", "network-vpn"];

/// The part of the window with the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    Nav,
    Commands,
    #[default]
    List,
}

/// The command bar's commands, each id its index here; Organize is always the first.
const ORGANIZE: u32 = 0;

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
    acts: Vec<Option<Outcome>>,
    pub details: DetailsPane,
    /// The command bar or the list: the part with the keyboard while the nav row has none
    /// ([`Folder::part`]).
    pub focus: Part,
    /// The look took the shell layout at the last event or draw.
    on: bool,
}

fn cmd(label: String, out: Option<Outcome>) -> (String, bool, Option<Outcome>) {
    (label, out.is_some(), out)
}

/// The selection's commands in its menu's order, or the folder's tasks with none selected.
fn commands(row: Option<&Row>, s: &nm::Snapshot) -> Vec<(String, bool, Option<Outcome>)> {
    let on = |live: bool, o: Outcome| live.then_some(o);
    match row {
        None => vec![
            cmd(
                tr!("folder-cmd-wireguard"),
                on(s.nm_running, Outcome::NewWireGuard),
            ),
            cmd(tr!("folder-cmd-import"), on(s.nm_running, Outcome::Import)),
            cmd(
                tr!("folder-cmd-create-hotspot"),
                hotspot_radio(s).map(|d| Outcome::CreateHotspot(d.path.clone())),
            ),
        ],
        Some(Row::Device(path)) => {
            let Some(d) = s.devices.iter().find(|d| &d.path == path) else {
                return Vec::new();
            };
            let (live, p) = (d.managed, || path.clone());
            let toggle = match live {
                true => tr!("folder-cmd-disable"),
                false => tr!("folder-cmd-enable"),
            };
            let mut c = vec![
                cmd(toggle, Some(Outcome::Toggle(p()))),
                cmd(tr!("folder-cmd-status"), on(live, Outcome::OpenStatus(p()))),
                cmd(tr!("folder-cmd-repair"), on(live, Outcome::Repair(p()))),
            ];
            if d.kind == nm::Kind::Wifi {
                c.push(cmd(
                    tr!("folder-cmd-wireless"),
                    on(live, Outcome::ViewWireless(p())),
                ));
                c.push(match d.hotspot.is_some() {
                    true => cmd(
                        tr!("folder-cmd-stop-hotspot"),
                        Some(Outcome::StopHotspot(p())),
                    ),
                    false => cmd(
                        tr!("folder-cmd-create-hotspot"),
                        on(live, Outcome::CreateHotspot(p())),
                    ),
                });
            }
            c
        }
        Some(Row::Vpn(conn)) => {
            let active = (s.vpns.iter()).any(|v| &v.conn_path == conn && v.live());
            vec![match active {
                true => cmd(
                    tr!("folder-cmd-disconnect"),
                    Some(Outcome::VpnDown(conn.clone())),
                ),
                false => cmd(
                    tr!("folder-cmd-connect"),
                    Some(Outcome::VpnUp(conn.clone())),
                ),
            }]
        }
    }
}

/// Organize's rows: Rename, live for a device with a profile; Delete and Properties, live for a
/// saved VPN, then Saved Network Keys. Properties on a managed device opens its Status sheet,
/// which holds its addresses.
fn organize(row: Option<&Row>, s: &nm::Snapshot) -> Vec<(MenuItem, Option<Outcome>)> {
    let (rename, delete, properties) = match row {
        Some(Row::Vpn(c)) => (
            None,
            Some(Outcome::VpnDelete(c.clone())),
            Some(Outcome::VpnProperties(c.clone())),
        ),
        Some(Row::Device(p)) => {
            let d = s.devices.iter().find(|d| &d.path == p);
            let live = d.is_some_and(|d| d.managed);
            let named = d.is_some_and(|d| d.renamable().is_some());
            (
                named.then(|| Outcome::Rename(p.clone())),
                None,
                live.then(|| Outcome::OpenStatus(p.clone())),
            )
        }
        None => (None, None, None),
    };
    let row = |label: String, out: Option<Outcome>| (item(&label, out.is_some()), out);
    vec![
        row(tr!("folder-rename"), rename),
        row(tr!("folder-delete"), delete),
        row(tr!("folder-properties"), properties),
        (MenuItem::Separator, None),
        row(tr!("folder-saved-keys"), Some(Outcome::SavedKeys)),
    ]
}

/// The details pane's facts for the selection, or for the folder.
fn facts(row: Option<&Row>, s: &nm::Snapshot, shown: usize, icon: Option<&Canvas>) -> Facts {
    let icon = icon.cloned();
    let fact = |name: String, value: String| (name, value);
    if !s.nm_running {
        return Facts {
            icon,
            title: tr!("folder-nm-not-running"),
            ..Facts::default()
        };
    }
    match row {
        Some(Row::Device(path)) => match s.devices.iter().find(|d| &d.path == path) {
            Some(d) => Facts {
                icon,
                title: d.name().to_string(),
                subtitle: type_lan(),
                rows: vec![
                    fact(tr!("folder-fact-status"), device_status(d)),
                    fact(tr!("folder-fact-device"), d.product.clone()),
                ],
            },
            None => Facts::default(),
        },
        Some(Row::Vpn(conn)) => match s.vpns.iter().find(|v| &v.conn_path == conn) {
            Some(v) => Facts {
                icon,
                title: v.name.clone(),
                subtitle: type_vpn(),
                rows: vec![
                    fact(tr!("folder-fact-status"), vpn_status(v)),
                    fact(tr!("folder-fact-type"), nm::vpn_kind_label(&v.kind)),
                ],
            },
            None => Facts::default(),
        },
        None => Facts {
            icon,
            title: tr!("folder-name"),
            subtitle: tr!("folder-items", count = shown),
            rows: Vec::new(),
        },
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
    pub fn follow_look(&mut self, s: &nm::Snapshot, ctx: &Ctx) -> bool {
        let on = is_shell(&ctx.theme);
        if on == self.shell.on {
            return false;
        }
        self.shell.on = on;
        self.popup = None;
        self.popup_for = None;
        self.pane.focus = None;
        self.list.view.edit = None;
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
    pub(super) fn sync_shell(&mut self, s: &nm::Snapshot) {
        let row = self.list.selected().and_then(|i| self.rows.get(i)).cloned();
        let big = match &row {
            Some(Row::Device(path)) => match s.devices.iter().find(|d| &d.path == path) {
                Some(d) if d.kind == nm::Kind::Wifi => Some(1),
                _ => Some(0),
            },
            Some(Row::Vpn(_)) => Some(2),
            None => None,
        };
        let small = (row.as_ref())
            .and(self.list.selected())
            .and_then(|i| self.list.view.rows.get(i))
            .and_then(|r| r.icon.as_deref());
        let icon = match big {
            Some(i) => self.big_icons[i].as_ref().or(small),
            None => self.folder_icon.as_ref(),
        };
        let f = facts(row.as_ref(), s, self.rows.len(), icon);
        self.shell.details.set(f);
        let mut acts = vec![None];
        let mut items = vec![(
            tr!("folder-cmd-organize"),
            Item::new("", ORGANIZE).drop(Drop::Menu),
        )];
        for (label, on, out) in commands(row.as_ref(), s) {
            items.push((label, Item::new("", acts.len() as u32).enabled(on)));
            acts.push(out);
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

    fn bar_out(&mut self, out: cmdbar::Out, s: &nm::Snapshot, ctx: &Ctx) -> Outcome {
        match out {
            cmdbar::Out::None => Outcome::None,
            cmdbar::Out::Redraw => Outcome::Redraw,
            cmdbar::Out::Run(id) => {
                (self.shell.acts.get(id as usize).cloned().flatten()).unwrap_or(Outcome::Redraw)
            }
            cmdbar::Out::Menu(ORGANIZE, under) => {
                let row = self.list.selected().and_then(|i| self.rows.get(i)).cloned();
                self.popup_for = row.as_ref().map(|r| r.key().to_string());
                self.open_rows(organize(row.as_ref(), s), under, ctx)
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
                        let out = id.and_then(|id| self.shell.acts.get(id as usize).cloned());
                        (m, out.flatten())
                    })
                    .collect();
                let row = self.list.selected().and_then(|i| self.rows.get(i));
                self.popup_for = row.map(|r| r.key().to_string());
                self.open_rows(rows, under, ctx)
            }
        }
    }

    fn open_rows(
        &mut self,
        rows: Vec<(MenuItem, Option<Outcome>)>,
        under: Rect,
        ctx: &Ctx,
    ) -> Outcome {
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

    fn nav_out(
        &mut self,
        out: nav::Out,
        l: &navrow::Layout,
        s: &nm::Snapshot,
        ctx: &Ctx,
    ) -> Outcome {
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
                        (m, argv.map(Outcome::Spawn))
                    })
                    .collect();
                self.open_rows(rows, under, ctx)
            }
            nav::Out::Refresh => Outcome::Refresh,
            nav::Out::Back | nav::Out::Forward | nav::Out::Redraw => Outcome::Redraw,
        }
    }

    /// The pointer under the shell layout, ahead of the list: the nav row's and the command
    /// bar's presses and the releases ending a hold there are theirs. `None` with whether they
    /// relit for the rest, which go on to the list.
    pub fn shell_pointer(
        &mut self,
        p: &PointerInput,
        s: &nm::Snapshot,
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
            let out = self.commit_rename();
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
            return (Some(self.bar_out(out, s, ctx)), false);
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
    pub fn shell_key(&mut self, k: &KeyInput, s: &nm::Snapshot, ctx: &Ctx) -> Option<Outcome> {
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
            return Some(self.bar_out(out, s, ctx));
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
                    self.bar_out(out, s, ctx)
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
    pub fn paste(&mut self, text: &str, s: &nm::Snapshot) -> Outcome {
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
        self.editing() || (self.shell.on && self.shell.nav.blinks())
    }

    /// Keeps the rows whose name holds the search's text, the selection and a rename box on
    /// their row while it stays.
    pub(super) fn filter(&mut self, s: &nm::Snapshot) {
        let key_at = |i: usize| self.rows.get(i).map(|r| r.key().to_string());
        let keep = self.list.selected().and_then(key_at);
        let edit = (self.list.view.edit.as_ref()).and_then(|(i, _)| key_at(*i));
        let want = self.search_text().to_lowercase();
        let shown: Vec<usize> = (0..self.all_rows.len())
            .filter(|&i| {
                let name = self.all_cells[i].cells.first().map_or("", String::as_str);
                want.is_empty() || name.to_lowercase().contains(&want)
            })
            .collect();
        self.rows = shown.iter().map(|&i| self.all_rows[i].clone()).collect();
        let view = &mut self.list.view;
        view.rows = shown.iter().map(|&i| self.all_cells[i].clone()).collect();
        let missed = s.nm_running && !want.is_empty() && shown.is_empty();
        view.note = missed.then(shellview::no_match);
        let devices = (self.rows.iter())
            .filter(|r| matches!(r, Row::Device(_)))
            .count();
        view.groups = Vec::new();
        if devices > 0 {
            view.groups.push(listview::Group {
                title: type_lan(),
                first: 0,
            });
        }
        if self.rows.len() > devices {
            view.groups.push(listview::Group {
                title: type_vpn(),
                first: devices,
            });
        }
        let at =
            |key: Option<String>| key.and_then(|k| self.rows.iter().position(|r| r.key() == k));
        view.selection.set_only(at(keep));
        view.top = view.top.min(view.rows.len().saturating_sub(1));
        match (at(edit), view.edit.as_mut()) {
            (Some(j), Some((i, _))) => *i = j,
            _ => view.edit = None,
        }
        self.set_details(s);
    }

    pub(super) fn draw_shell(&self, c: &mut Canvas, sl: &ShellLayout, ctx: &Ctx) {
        let px = ctx.theme.fonts.size_px;
        let paint = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        c.fill_rect(c.bounds(), ctx.theme.colors.window);
        self.list.draw(c, sl.list, ctx);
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
            "connections",
            &tr!("folder-list"),
        );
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
