//! The window's tabs. The open tab lives in the window itself; each other tab keeps its folder,
//! history, view, selection and scroll in a [`TabState`] until it opens again and re-lists.
//! Session restore brings back each tab's folder and view and which tab showed ([`Restored`]).

use crate::commands::{mode_from_name, mode_name};
use crate::place::Place;
use crate::{BTN_LEFT, Explorer, reopen_arg};
use repriseapp::{Ctx, Reply};
use reprisefs::history::History;
use reprisekit::access::Tree;
use reprisekit::controls::shellview::{self, Mode};
use reprisekit::controls::tabstrip::{self, DocHit, DocLayout, Drag};
use reprisekit::look::Paint;
use reprisekit::raster::Canvas;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

pub const BTN_MIDDLE: u32 = 0x112;
/// How far a held tab moves before it is dragged, logical px.
const DRAG_PX: i32 = 4;

pub(crate) struct TabState {
    /// Names the tab for as long as it lives, through moves and closes around it. The open tab's
    /// slot in the list keeps its id while the window holds its state.
    pub(crate) id: u64,
    pub(crate) place: Place,
    history: History<Place>,
    mode: Mode,
    sort: Option<(usize, bool)>,
    selected: Vec<PathBuf>,
    /// The view's `top` and `left`.
    scroll: (usize, i32),
    /// [`Explorer::on_drive`] of its folder.
    on_drive: Option<PathBuf>,
}

impl TabState {
    pub(crate) fn at(place: Place, mode: Mode, sort: Option<(usize, bool)>) -> TabState {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        TabState {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            history: History::new(place.clone()),
            place,
            mode,
            sort,
            selected: Vec::new(),
            scroll: (0, 0),
            on_drive: None,
        }
    }
}

/// Leads the one argument a folder window reopens with, of one tab or several:
/// `--tabs=OPEN;MODE:PLACE;MODE:PLACE...`, OPEN the shown tab's index, each PLACE as
/// [`reopen_arg`] names it with `%` and `;` escaped as `%25` and `%3B`.
const TABS_ARG: &str = "--tabs=";
/// The longest argument session restore keeps.
const ARG_MAX: usize = 1024;

/// A window's tabs for session restore: each one's place and view in strip order, and the shown one.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Restored {
    pub(crate) list: Vec<(Place, Mode)>,
    pub(crate) open: usize,
}

impl Restored {
    /// The argument that reopens these tabs, a lone one too, so a restored window opens even when
    /// another restored one shows its place. A tab with no nameable place is left out, and tabs
    /// from the end make room past [`ARG_MAX`]; the shown tab always stays, past it too when it
    /// is the last one left, and the window names none without it.
    pub(crate) fn arg(&self) -> Option<String> {
        let named = |p: &Place| reopen_arg(p).filter(|a| !a.contains(char::is_control));
        let mut kept: Vec<(usize, String)> = (self.list.iter().enumerate())
            .filter_map(|(i, (place, mode))| {
                let place = named(place)?.replace('%', "%25").replace(';', "%3B");
                Some((i, format!("{}:{place}", mode_name(*mode))))
            })
            .collect();
        loop {
            let open = kept.iter().position(|(i, _)| *i == self.open)?;
            let mut arg = format!("{TABS_ARG}{open}");
            for (_, tab) in &kept {
                arg.push(';');
                arg.push_str(tab);
            }
            if arg.len() <= ARG_MAX || kept.len() == 1 {
                return Some(arg);
            }
            let last = kept.iter().rposition(|(i, _)| *i != self.open)?;
            kept.remove(last);
        }
    }

    /// The tabs [`Restored::arg`] named in `arg`; None for any other argument.
    pub(crate) fn parse(arg: &str) -> Option<Restored> {
        let mut parts = arg.strip_prefix(TABS_ARG)?.split(';');
        let open = parts.next()?.parse().ok()?;
        let list = parts
            .map(|tab| {
                let (mode, place) = tab.split_once(':')?;
                let place = place.replace("%3B", ";").replace("%25", "%");
                let (place, _) = Place::read_address(&place, None, &[])?;
                Some((place, mode_from_name(mode)))
            })
            .collect::<Option<Vec<_>>>()?;
        (open < list.len()).then_some(Restored { list, open })
    }
}

/// What a left press in the strip is holding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabPress {
    /// A tab, `grab` px right of its left edge, pressed at `x`.
    Tab {
        tab: usize,
        x: i32,
        grab: i32,
    },
    Close(usize),
    Add,
    Arrow,
}

impl Explorer {
    /// The strip laid out, while the window has more than one tab.
    pub(crate) fn tab_layout(&self, ctx: &Ctx) -> Option<DocLayout> {
        let area = self.layout(ctx).tabs?;
        let px = ctx.theme.fonts.size_px;
        let strip = &self.tabs.strip;
        Some(tabstrip::doc_layout(
            &ctx.text,
            px,
            strip,
            area,
            ctx.theme.text,
        ))
    }

    pub(crate) fn draw_tabs(&self, c: &mut Canvas, on_glass: bool, ctx: &Ctx) {
        let Some(l) = self.tab_layout(ctx) else {
            return;
        };
        let paint = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        match on_glass {
            true => c.clear_rect(l.area),
            false => c.fill_rect(l.area, paint.cs.button_face),
        }
        let px = ctx.theme.fonts.size_px;
        tabstrip::doc_draw(c, &ctx.text, &paint, &self.tabs.strip, &l, on_glass, px);
    }

    /// Each tab wears its place's icon ([`crate::icons::chrome_icon_unread`]).
    pub(crate) fn wear_tab_icons(&mut self, ctx: &mut Ctx) {
        let open = self.tabs.strip.open;
        let names: Vec<Vec<&str>> = (self.tabs.list.iter().enumerate())
            .map(|(i, t)| match i == open {
                true => self.place_icon_names(&self.place),
                false => self.place_icon_names(&t.place),
            })
            .collect();
        let px = ctx.theme.text.icon(tabstrip::DOC_ICON);
        self.tabs.strip.icons = (names.iter())
            .map(|names| {
                crate::icons::chrome_icon_unread(&mut self.chrome_waits, &mut ctx.icons, names, px)
            })
            .collect();
    }

    pub(crate) fn access_tabs(&self, tree: &mut Tree, ctx: &Ctx) {
        if let Some(l) = self.tab_layout(ctx) {
            tabstrip::doc_access(&self.tabs.strip, &l, tree, reprisekit::access::ROOT, "tabs");
        }
    }

    /// The tabs as they stand, the open one at the window's place and view.
    pub(crate) fn restored(&self) -> Restored {
        let open = self.tabs.strip.open;
        let list = (self.tabs.list.iter().enumerate())
            .map(|(i, t)| match i == open {
                true => (self.place.clone(), self.own_mode()),
                false => (t.place.clone(), t.mode),
            })
            .collect();
        Restored { list, open }
    }

    /// A restored window's tabs: `r`'s open tab is the one the window shows.
    pub(crate) fn restore_tabs(&mut self, r: Restored, ctx: &mut Ctx) {
        let mut tabs = reprisekit::controls::doctabs::Tabs::new();
        tabs.strip.adder_menu = false;
        for (place, mode) in r.list {
            let label = self.title_of(&place);
            tabs.push(TabState::at(place, mode, self.sv.sort), label);
        }
        tabs.select(r.open);
        let mode = tabs.list[r.open].mode;
        self.tabs = tabs;
        self.wear_tab_icons(ctx);
        if mode != self.sv.mode {
            self.show_mode(mode, ctx);
        }
    }

    /// The open tab as it stands, its history taken out of the window.
    fn take_tab(&mut self) -> TabState {
        let history = std::mem::replace(&mut self.history, History::new(self.place.clone()));
        TabState {
            id: self.tabs.list[self.tabs.strip.open].id,
            place: self.place.clone(),
            history,
            mode: self.own_mode(),
            sort: self.sv.sort,
            selected: self.selection_paths(),
            scroll: (self.sv_layout.shown_top(&self.sv), self.sv.left),
            on_drive: self.on_drive.clone(),
        }
    }

    /// What stands in tab `i`'s slot while the window holds its state.
    fn placeholder(&self, i: usize) -> TabState {
        TabState {
            id: self.tabs.list[i].id,
            ..TabState::at(self.place.clone(), self.sv.mode, self.sv.sort)
        }
    }

    /// Opens `t` in the window: its folder lists again, then its selection and scroll come back.
    fn put_tab(&mut self, t: TabState, ctx: &mut Ctx) -> Reply {
        if let Some(d) = self.drag.as_mut() {
            d.tab = None;
        }
        self.popup = None;
        self.drop_rename_box();
        self.departures.settle();
        self.opened_to_search = false;
        // What waits on the listing belongs to the tab left, so it goes, even when this tab
        // shows the same folder.
        if let Some(r) = &mut self.reading {
            r.after.clear();
        }
        self.history = t.history;
        self.folder_mode = None;
        // A view picked in the folder since, in this tab or another, wins over the tab's.
        let mode = (t.place.sort_key().and_then(|k| self.settings.own_view(&k))).unwrap_or(t.mode);
        self.sv.set_mode(mode);
        self.sv.sort = t.sort;
        self.tab_view = Some((t.place.clone(), t.selected, t.scroll));
        // A tab on the folder shown relists it, which would keep the field's typing.
        self.reset_address_here(ctx);
        let gone = (t.on_drive).is_some_and(|root| !reprisefs::listing::is_mount_root(&root));
        let place = match gone {
            true => Place::Computer,
            false => t.place,
        };
        if gone {
            self.history.replace(place.clone());
        }
        let reply = self.show(place, ctx);
        self.follow_tab_view(ctx);
        Reply {
            redraw_all: true,
            ..reply
        }
    }

    /// Gives a tab that opened its selection and scroll back once its listing has landed.
    pub(crate) fn follow_tab_view(&mut self, ctx: &mut Ctx) {
        if self.reading.is_some() {
            return;
        }
        let Some((place, selected, (top, left))) = self.tab_view.take() else {
            return;
        };
        if place != self.place {
            return;
        }
        self.select_paths(&selected);
        self.restore_scroll(top, left, ctx);
        self.refresh_chrome(ctx);
    }

    pub(crate) fn switch_tab(&mut self, to: usize, ctx: &mut Ctx) -> Reply {
        let from = self.tabs.strip.open;
        if to == from || to >= self.tabs.list.len() {
            return Reply::none();
        }
        let blank = self.placeholder(to);
        self.tabs.list[from] = self.take_tab();
        self.tabs.select(to);
        let t = std::mem::replace(&mut self.tabs.list[to], blank);
        self.put_tab(t, ctx)
    }

    /// Folder `from` was renamed or moved to `to`: each tab but the open one, its history and
    /// its selection follow it to the new path.
    pub(crate) fn tabs_follow_rename(&mut self, from: &Path, to: &Path, ctx: &mut Ctx) {
        let open = self.tabs.strip.open;
        let mut moved = Vec::new();
        for (i, t) in self
            .tabs
            .list
            .iter_mut()
            .enumerate()
            .filter(|(i, _)| *i != open)
        {
            t.history.rewrite(|p| p.renamed(from, to));
            for s in &mut t.selected {
                if let Some(there) = crate::place::renamed_path(s, from, to) {
                    *s = there;
                }
            }
            if let Some(p) = t.place.renamed(from, to) {
                t.place = p;
                moved.push(i);
            }
        }
        for i in moved {
            self.tabs.strip.labels[i] = self.title_of(&self.tabs.list[i].place);
        }
        self.wear_tab_icons(ctx);
    }

    /// Names each tab on a mounted share's own folder after the share. One whose share went keeps
    /// the name.
    pub(crate) fn label_share_tabs(&mut self) {
        for i in 0..self.tabs.list.len() {
            let place = match i == self.tabs.strip.open {
                true => &self.place,
                false => &self.tabs.list[i].place,
            };
            if let Place::Folder(dir) = place
                && let Some(share) = self.shares.share_at(dir)
            {
                self.tabs.strip.labels[i] = share.name.clone();
            }
        }
    }

    /// Ctrl+T: the folder shown again in a new tab with its own history.
    pub(crate) fn new_tab(&mut self, ctx: &mut Ctx) -> Reply {
        let t = TabState::at(self.place.clone(), self.own_mode(), self.sv.sort);
        self.tabs.push(t, self.title_of(&self.place));
        self.wear_tab_icons(ctx);
        self.switch_tab(self.tabs.list.len() - 1, ctx)
    }

    /// File > New Window and Ctrl+N: the place shown in another window; a compressed folder
    /// opens there at its top, and a server's shares by connecting to the server.
    pub(crate) fn new_window(&self) -> Reply {
        self.window_on(&self.place)
    }

    pub(crate) fn window_on(&self, place: &Place) -> Reply {
        let place: Vec<OsString> = match (place, place.path()) {
            (Place::Archive(file, _), _) => vec!["--archive".into(), file.into()],
            (Place::Network(uri), _) if *place != Place::network() => vec![uri.into()],
            (_, Some(dir)) => vec![dir.into()],
            (p, None) => reopen_arg(p).into_iter().map(OsString::from).collect(),
        };
        let argv: Vec<&OsStr> = [
            OsStr::new("reprise-explorer"),
            OsStr::new(crate::NEW_WINDOW),
        ]
        .into_iter()
        .chain(place.iter().map(OsString::as_os_str))
        .collect();
        crate::spawn_in(&argv, "reprise-explorer")
    }

    /// Middle-click on a folder and its menu's Open in New Tab: a tab behind the open one.
    pub(crate) fn open_in_new_tab(&mut self, place: Place, ctx: &mut Ctx) -> Reply {
        // A pinned share or server connects in this tab: till then it has nothing to list.
        if self.awaits_server(&place) {
            return self.go(place, ctx);
        }
        let label = self.title_of(&place);
        let t = TabState::at(place, self.own_mode(), self.sv.sort);
        self.tabs.push(t, label);
        self.wear_tab_icons(ctx);
        Reply::redraw_all()
    }

    /// Closes tab `i`; closing the last one closes the window.
    pub(crate) fn close_tab(&mut self, i: usize, ctx: &mut Ctx) -> Reply {
        if self.tabs.list.len() <= 1 {
            return self.close(ctx);
        }
        let open = self.tabs.strip.open;
        self.tabs.close(i);
        self.tab_press = None;
        if i != open {
            return Reply::redraw_all();
        }
        let to = self.tabs.strip.open;
        let blank = self.placeholder(to);
        let t = std::mem::replace(&mut self.tabs.list[to], blank);
        self.put_tab(t, ctx)
    }

    pub(crate) fn cycle_tab(&mut self, back: bool, ctx: &mut Ctx) -> Reply {
        let mut strip = self.tabs.strip.clone();
        if !strip.cycle(back) {
            return Reply::none();
        }
        self.switch_tab(strip.open, ctx)
    }

    /// A press in the strip; `None` when it landed elsewhere.
    pub(crate) fn tab_strip_press(
        &mut self,
        x: i32,
        y: i32,
        button: u32,
        ctx: &mut Ctx,
    ) -> Option<Reply> {
        let l = self.tab_layout(ctx).filter(|l| l.area.contains(x, y))?;
        let hit = tabstrip::doc_hit(&l, x, y);
        Some(match (button, hit) {
            (BTN_MIDDLE, DocHit::Tab(i) | DocHit::Close(i)) => self.close_tab(i, ctx),
            (BTN_LEFT, DocHit::Tab(i)) => {
                let grab = x - l.tabs[i].x;
                self.tab_press = Some(TabPress::Tab { tab: i, x, grab });
                Reply {
                    redraw: true,
                    ..self.switch_tab(i, ctx)
                }
            }
            (BTN_LEFT, DocHit::Close(i)) => {
                self.tabs.strip.press(DocHit::Close(i));
                self.tab_press = Some(TabPress::Close(i));
                Reply::redraw()
            }
            (BTN_LEFT, DocHit::Add) => {
                self.tabs.strip.press(DocHit::Add);
                self.tab_press = Some(TabPress::Add);
                Reply::redraw()
            }
            (BTN_LEFT, DocHit::Back | DocHit::Forward) => {
                (self.tabs.strip).press_arrow(&l, hit == DocHit::Forward);
                self.tab_press = Some(TabPress::Arrow);
                Reply::redraw()
            }
            _ => Reply::none(),
        })
    }

    /// The pointer moved: a held tab follows it, else the strip lights what it is over. `Ok`
    /// when the strip took the motion, else whether its lit part changed.
    pub(crate) fn tab_strip_motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> Result<Reply, bool> {
        let Some(l) = self.tab_layout(ctx) else {
            return Err(false);
        };
        if let Some(TabPress::Tab { tab, x: x0, grab }) = self.tab_press {
            let strip = &mut self.tabs.strip;
            if strip.dragging.is_none() && (x - x0).abs() >= DRAG_PX {
                strip.dragging = Some(Drag { tab, grab, x });
            }
            if strip.dragging.is_some() {
                self.tabs.drag_to(&l, x);
                return Ok(Reply::redraw());
            }
            return Ok(Reply::none());
        }
        let inside = l.area.contains(x, y);
        let hit = match inside {
            true => tabstrip::doc_hit(&l, x, y),
            false => DocHit::Empty,
        };
        let lit = self.tabs.strip.doc_hover(hit);
        match inside {
            true => Ok(Reply {
                redraw: lit,
                ..Reply::none()
            }),
            false => Err(lit),
        }
    }

    /// The release of a press the strip took; `None` when it took none.
    pub(crate) fn tab_strip_release(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Option<Reply> {
        let press = self.tab_strip_let_go()?;
        let l = self.tab_layout(ctx);
        let hit = l
            .as_ref()
            .filter(|l| l.area.contains(x, y))
            .map_or(DocHit::Empty, |l| tabstrip::doc_hit(l, x, y));
        Some(match press {
            TabPress::Close(i) if hit == DocHit::Close(i) => self.close_tab(i, ctx),
            TabPress::Add if hit == DocHit::Add => self.new_tab(ctx),
            _ => Reply::redraw(),
        })
    }

    /// Ends a press on the strip, a dragged tab left where the drag put it; the press it ended.
    pub(crate) fn tab_strip_let_go(&mut self) -> Option<TabPress> {
        let press = self.tab_press.take()?;
        let strip = &mut self.tabs.strip;
        strip.held = None;
        strip.dragging = None;
        strip.hot_close = None;
        strip.hot_adder = None;
        Some(press)
    }

    /// A middle press: on a tab it closes it, on a folder in the view it opens it behind, or
    /// connects or mounts it here when it has no folder yet ([`Explorer::open_unmounted`]). The
    /// address field's open lists take it first, as they take a left press, and an open rename
    /// box takes it in the box and ignores it elsewhere.
    pub(crate) fn middle_press(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
        self.popup = None;
        if let Some(reply) = self.address_press_outside(x, y, ctx) {
            return reply;
        }
        if let Some(reply) = self.field_middle_press(x, y, ctx) {
            return reply;
        }
        if self.renaming() {
            return Reply::none();
        }
        if let Some(reply) = self.tab_strip_press(x, y, BTN_MIDDLE, ctx) {
            return reply;
        }
        let lay = self.layout(ctx);
        if !lay.view.contains(x, y) {
            return Reply::none();
        }
        let sl = self.view_layout(lay.view, ctx);
        match shellview::hit(&self.sv, &sl, x, y, &ctx.text, ctx.theme.fonts.size_px) {
            shellview::Hit::Entry(i) => {
                let Some(it) = self.items.get(i).filter(|it| it.is_dir).cloned() else {
                    return Reply::none();
                };
                if !crate::place::on_disk(&it) && self.shell_row(i).is_none() {
                    self.sv.selection.set_only(Some(i));
                    return self.open_unmounted(ctx).unwrap_or_else(Reply::redraw);
                }
                self.open_folder(&it, crate::Follow::NewTab, ctx)
            }
            _ => Reply::none(),
        }
    }

    /// The tab under (`x`, `y`), its close box counting as the tab.
    pub(crate) fn tab_at(&self, x: i32, y: i32, ctx: &Ctx) -> Option<usize> {
        let l = self.tab_layout(ctx).filter(|l| l.area.contains(x, y))?;
        match tabstrip::doc_hit(&l, x, y) {
            DocHit::Tab(i) | DocHit::Close(i) => Some(i),
            _ => None,
        }
    }

    pub(crate) fn tab_strip_leave(&mut self) {
        if self.tab_press.is_none() {
            self.tabs.strip.doc_hover(DocHit::Empty);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::tests::{test_ctx, test_explorer};

    fn folders() -> (tempfile::TempDir, [PathBuf; 3]) {
        let dir = tempfile::tempdir().expect("a temp dir");
        let names = ["one", "two", "three"].map(|n| dir.path().join(n));
        for d in &names {
            std::fs::create_dir(d).expect("mkdir");
            for f in ["a.txt", "b.txt", "c.txt"] {
                std::fs::write(d.join(f), "x").expect("write");
            }
        }
        for i in 0..80 {
            std::fs::write(names[1].join(format!("z{i:02}.txt")), "x").expect("write");
        }
        (dir, names)
    }

    fn labels(ex: &Explorer) -> Vec<String> {
        ex.tabs.strip.labels.clone()
    }

    #[test]
    fn ctrl_n_opens_the_place_shown_in_another_window() {
        let (_dir, [one, ..]) = folders();
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(one.clone()), &mut ctx);
        let cmd = crate::commands::command_for_key(u32::from('n'), true, false, false);
        assert_eq!(cmd, Command::NewWindow);
        let r = ex.run(cmd, &mut ctx);
        let argv: Vec<OsString> = vec![
            "reprise-explorer".into(),
            crate::NEW_WINDOW.into(),
            one.clone().into(),
        ];
        assert_eq!(r.spawn, [argv]);
        assert_eq!(ex.place, Place::Folder(one), "this window stays");
        ex.go(Place::Computer, &mut ctx);
        let r = ex.run(Command::NewWindow, &mut ctx);
        let argv: Vec<OsString> = vec![
            "reprise-explorer".into(),
            crate::NEW_WINDOW.into(),
            "Computer".into(),
        ];
        assert_eq!(r.spawn, [argv]);
        ex.arrive(Place::Network("smb://nas/".into()), &mut ctx);
        let r = ex.run(Command::NewWindow, &mut ctx);
        let argv: Vec<OsString> = vec![
            "reprise-explorer".into(),
            crate::NEW_WINDOW.into(),
            "smb://nas/".into(),
        ];
        assert_eq!(r.spawn, [argv], "a server's shares open on that server");
    }

    #[test]
    fn ctrl_t_opens_the_same_folder_and_ctrl_w_closes_back_to_one() {
        let (_dir, [one, ..]) = folders();
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(one.clone()), &mut ctx);
        assert_eq!(labels(&ex), ["one"]);
        assert!(ex.layout(&ctx).tabs.is_none(), "one tab shows no strip");
        ex.run(Command::NewTab, &mut ctx);
        assert_eq!(labels(&ex), ["one", "one"]);
        assert_eq!(ex.tabs.strip.open, 1);
        assert_eq!(ex.place, Place::Folder(one.clone()));
        assert!(!ex.history.can_back(), "a new tab starts its own history");
        let lay = ex.layout(&ctx);
        let strip = lay.tabs.expect("two tabs show the strip");
        assert_eq!(strip.y, lay.rebar.bottom());
        assert_eq!(lay.etch_y, strip.bottom(), "the strip closes the rebar");
        ex.run(Command::CloseTab, &mut ctx);
        assert_eq!(labels(&ex), ["one"]);
        let reply = ex.run(Command::CloseTab, &mut ctx);
        assert!(reply.quit, "the last tab closes the window");
    }

    #[test]
    fn each_tab_keeps_its_folder_history_view_selection_and_scroll() {
        let (_dir, [one, two, three]) = folders();
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(one.clone()), &mut ctx);
        ex.go(Place::Folder(two.clone()), &mut ctx);
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.select_paths(&[two.join("b.txt")]);
        ex.restore_scroll(4, 0, &ctx);
        assert_eq!(ex.sv.top, 4, "Details scrolls by rows");

        ex.run(Command::NewTab, &mut ctx);
        ex.go(Place::Folder(three.clone()), &mut ctx);
        ex.run(Command::Mode(Mode::List), &mut ctx);
        ex.select_paths(&[three.join("c.txt")]);
        assert_eq!(labels(&ex), ["two", "three"]);

        ex.run(Command::NextTab { back: true }, &mut ctx);
        assert_eq!(ex.tabs.strip.open, 0);
        assert_eq!(ex.place, Place::Folder(two.clone()));
        assert_eq!(ex.sv.mode, Mode::Details);
        assert_eq!(ex.selected_paths(), [two.join("b.txt")]);
        assert_eq!(ex.sv.top, 4, "its scroll came back");
        assert!(ex.history.can_back(), "the first tab's history came back");
        ex.run(Command::Back, &mut ctx);
        assert_eq!(ex.place, Place::Folder(one.clone()));

        ex.run(Command::NextTab { back: false }, &mut ctx);
        assert_eq!(ex.place, Place::Folder(three.clone()));
        assert_eq!(ex.sv.mode, Mode::List);
        assert_eq!(ex.selected_paths(), [three.join("c.txt")]);
        assert!(ex.history.can_back(), "its own history: two, then three");
        ex.run(Command::NextTab { back: false }, &mut ctx);
        assert_eq!(ex.place, Place::Folder(one), "Ctrl+Tab goes round");
    }

    #[test]
    fn a_folder_opens_in_a_tab_behind_and_closing_the_open_tab_opens_its_neighbour() {
        let (_dir, [one, two, _]) = folders();
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(_dir.path().to_path_buf()), &mut ctx);
        let i = ex.index_of(&two).expect("two is listed");
        ex.sv.selection.set_only(Some(i));
        ex.run(Command::OpenInNewTab, &mut ctx);
        assert_eq!(ex.tabs.strip.open, 0, "the new tab opens behind");
        assert_eq!(ex.place, Place::Folder(_dir.path().to_path_buf()));
        assert_eq!(labels(&ex)[1], "two");

        let lay = ex.layout(&ctx);
        let view = lay.view.inset(reprisekit::classic::widgets::FIELD_PAD);
        let j = ex.index_of(&one).expect("one is listed");
        let sl = ex.view_layout(lay.view, &ctx);
        let cell = sl.cells[j];
        assert!(view.contains(cell.x + 24, cell.y + 10));
        ex.pointer_inner(
            repriseapp::PointerInput::Press {
                x: cell.x + 24,
                y: cell.y + 10,
                button: BTN_MIDDLE,
                time: 0,
                mods: Default::default(),
            },
            &mut ctx,
        );
        assert_eq!(
            labels(&ex)[2],
            "one",
            "a middle-click opens a folder behind"
        );
        assert_eq!(ex.tabs.strip.open, 0);

        ex.switch_tab(1, &mut ctx);
        assert_eq!(ex.place, Place::Folder(two));
        ex.close_tab(1, &mut ctx);
        assert_eq!(ex.place, Place::Folder(one), "its right neighbour opens");
        assert_eq!(labels(&ex).len(), 2);

        let l = ex.tab_layout(&ctx).expect("the strip");
        let t = l.tabs[0];
        ex.pointer_inner(
            repriseapp::PointerInput::Press {
                x: t.x + 10,
                y: t.y + 5,
                button: BTN_MIDDLE,
                time: 0,
                mods: Default::default(),
            },
            &mut ctx,
        );
        assert_eq!(labels(&ex), ["one"], "a middle-click on a tab closes it");
        assert!(ex.layout(&ctx).tabs.is_none());
    }

    #[test]
    fn each_tab_wears_its_places_icon() {
        let (_dir, [one, _, _]) = folders();
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(one), &mut ctx);
        ex.open_in_new_tab(Place::Computer, &mut ctx);
        let sizes: Vec<_> = (ex.tabs.strip.icons.iter())
            .map(|i| i.as_ref().map(|i| (i.width, i.height)))
            .collect();
        assert_eq!(sizes, [Some((16, 16)); 2], "a 16 px icon per tab");
        let icons = &ex.tabs.strip.icons;
        assert_ne!(
            icons[0], icons[1],
            "the folder and Computer wear their own icons"
        );
        let computer = icons[1].clone();
        ex.switch_tab(1, &mut ctx);
        ex.close_tab(0, &mut ctx);
        assert_eq!(
            ex.tabs.strip.icons,
            [computer],
            "a closed tab's icon goes with it"
        );
    }

    #[test]
    fn a_tab_dragged_past_its_neighbour_takes_its_place() {
        let (_dir, [one, two, _]) = folders();
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(one), &mut ctx);
        ex.open_in_new_tab(Place::Folder(two), &mut ctx);
        let l = ex.tab_layout(&ctx).expect("the strip");
        let (a, b) = (l.tabs[0], l.tabs[1]);
        let y = a.y + 5;
        let press = repriseapp::PointerInput::Press {
            x: a.x + 10,
            y,
            button: BTN_LEFT,
            time: 0,
            mods: Default::default(),
        };
        ex.pointer_inner(press, &mut ctx);
        ex.pointer_inner(
            repriseapp::PointerInput::Motion {
                x: b.x + b.width - 5,
                y,
            },
            &mut ctx,
        );
        assert_eq!(labels(&ex), ["two", "one"]);
        assert_eq!(ex.tabs.strip.open, 1, "the dragged tab stays open");
        ex.pointer_inner(
            repriseapp::PointerInput::Release {
                x: b.x + b.width - 5,
                y,
                button: BTN_LEFT,
                mods: Default::default(),
            },
            &mut ctx,
        );
        assert!(ex.tabs.strip.dragging.is_none());
    }
}
