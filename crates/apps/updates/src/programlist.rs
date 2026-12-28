//! `--uninstall` alone: the list of the programs that can be uninstalled. Uninstall... opens the
//! install sheet, and the list reads again once it has the focus back.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::rc::Rc;
use std::sync::mpsc::Receiver;

use repriseapp::ctxmenu::{self, Menu, Popup, item};
use repriseapp::detailslist::{list_input, wheel};
use repriseapp::keys::{dialog_key, form_input};
use repriseapp::oneshot;
use repriseapp::{
    App, BTN_LEFT, BTN_RIGHT, Caption, Ctx, DropForm, Event, MAIN, PointerInput, ReaderForm, Reply,
    WinId,
};
use reprisebus::instance::{self, Claim};
use repriseconf::search::word_starts;
use reprisefs::apps::AppId;
use reprisefs::software::Installation;
use reprisekit::access::{ROOT, Tree};
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::editmenu;
use reprisekit::controls::form::{self, CLOSE, Control, Form, Item};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::listview::{self, Column, Hit, Input, ListView, Row, Took};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::{kit_tr, tr};

use crate::guard;
use crate::installer::RAISE_WAIT;
use crate::programs::{self, Kind, Listed, Program, Source};

const BUS_NAME: &str = "org.reprise.Uninstall";
/// Hands an open list the name a later start was given.
const FIND_ACTION: &str = "find";
const CLIENT: (i32, i32) = (500, 400);
const MARGIN: i32 = 12;
const COL_W: i32 = CLIENT.0 - 2 * MARGIN;
const LIST: Rect = Rect::new(MARGIN, 34, COL_W, 282);
/// The header and three rows.
const LIST_LEAST: i32 = 75;
/// Stands in the form where the list draws.
const LIST_AT: &str = "list";
const NOTE_Y: i32 = 324;
const BTN_Y: i32 = CLIENT.1 - MARGIN - BUTTON_H;
const CLOSE_X: i32 = CLIENT.0 - MARGIN - BUTTON_W;
const ACT_W: i32 = 90;
const COLUMN_W: [i32; 3] = [listview::MIN_COL_W, 130, 70];
const NAME: usize = 0;
const KIND: usize = 1;
const SIZE: usize = 2;

const ACT: &str = "act";

fn kind_name(k: Kind) -> String {
    match k {
        Kind::Program => tr!("programs-kind-program"),
        Kind::Command => tr!("programs-kind-command"),
        Kind::Flatpak(Installation::System) => tr!("update-group-flatpak"),
        Kind::Flatpak(Installation::User) => tr!("programs-kind-flatpak-user"),
        Kind::Snap => tr!("installer-source-snap"),
        Kind::AppImage => tr!("installer-source-appimage"),
        Kind::Wine => tr!("programs-kind-wine"),
    }
}

fn row(p: &Program, icon: Option<Rc<Canvas>>) -> Row {
    let size = p.size.map(reprisefs::props::short_size).unwrap_or_default();
    Row::new(icon, vec![p.name.clone(), kind_name(p.kind), size])
}

fn sort(all: &mut [Program], (column, ascending): (usize, bool)) {
    all.sort_by_cached_key(|p| (reprisekit::names::natural_key(&p.name), p.target.clone()));
    match column {
        KIND => all.sort_by_cached_key(|p| kind_name(p.kind)),
        SIZE => all.sort_by_key(|p| p.size),
        _ => {}
    }
    if !ascending {
        all.reverse();
    }
}

fn unread_note(unread: &BTreeSet<Source>) -> Option<String> {
    let names: Vec<String> = (unread.iter())
        .map(|s| match s {
            Source::Packages => tr!("programs-unread-packages"),
            Source::Flatpak => tr!("programs-unread-flatpaks"),
            Source::Snap => tr!("programs-unread-snaps"),
        })
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    (!names.is_empty()).then(|| tr!("programs-unread", sources = guard::listed(&names)))
}

/// The list gives up height, and it and the lines around it the width.
fn lay(form: &mut Form, room: (i32, i32)) -> (i32, i32) {
    for id in ["head", LIST_AT, "system", "more"] {
        if let Some(it) = form.item_mut(id) {
            it.rect.width = COL_W.min(room.0 - 2 * MARGIN);
        }
    }
    form.give_height((LIST_AT, LIST.height, LIST_LEAST), CLIENT, room)
}

fn form(selected: bool) -> Form {
    let act = Rect::new(CLOSE_X - BUTTON_GAP - ACT_W, BTN_Y, ACT_W, BUTTON_H);
    let close = Rect::new(CLOSE_X, BTN_Y, BUTTON_W, BUTTON_H);
    let label = |id, y, text: String| Item::label_at(id, MARGIN, y, COL_W, &text);
    let items = vec![
        label("head", MARGIN, tr!("programs-head")),
        Item::new(LIST_AT, LIST, Control::Blank),
        label("system", NOTE_Y, tr!("programs-system")),
        label("more", NOTE_Y + LINE_H, tr!("programs-more")),
        Item::button(ACT, act, &tr!("programs-uninstall"), selected, true),
        Item::button(CLOSE, close, &kit_tr!("close"), true, false),
    ];
    Form::new(items).fits(FormScroll::new(&[ACT, CLOSE], lay))
}

struct ProgramList {
    form: Form,
    list: ListView,
    all: Vec<Program>,
    unread: BTreeSet<Source>,
    order: (usize, bool),
    list_focus: bool,
    found: Option<Receiver<Listed>>,
    waker: Option<repriseapp::Waker>,
    /// A sheet was opened, so what is installed may change behind the list.
    opened: bool,
    /// Uninstall... for the selected program.
    menu: Option<Popup<()>>,
    /// A program's name from Start's search, until the list is read.
    find: Option<String>,
    /// Later starts, each of which brings this window forward.
    again: Option<instance::Requests>,
}

impl ProgramList {
    fn new() -> ProgramList {
        let titles = [tr!("column-name"), tr!("programs-kind"), tr!("programs-size")];
        let mut form = form(false);
        form.set_focus(None);
        ProgramList {
            form,
            list: ListView {
                columns: (titles.iter().zip(COLUMN_W)).map(|(t, w)| Column::new(t, w)).collect(),
                focus_ring: true,
                sorts: true,
                sort: Some((NAME, true)),
                note: Some(tr!("programs-reading")),
                ..ListView::default()
            },
            all: Vec::new(),
            unread: BTreeSet::new(),
            order: (NAME, true),
            list_focus: true,
            found: None,
            waker: None,
            opened: false,
            menu: None,
            find: None,
            again: None,
        }
    }

    /// On a thread nothing joins: the package manager may take long to answer.
    fn read(&mut self) {
        let Some(waker) = self.waker.clone().filter(|_| self.found.is_none()) else {
            return;
        };
        let (poster, found) = repriseapp::Poster::channel(waker);
        std::thread::spawn(move || poster.post(programs::read()));
        self.found = Some(found);
    }

    fn list_rect(&self) -> Rect {
        self.form.rect(LIST_AT).unwrap_or_default()
    }

    fn selected(&self) -> Option<&Program> {
        self.all.get(self.list.selection.single()?)
    }

    /// Keeps the selected program; where that went none is selected, as nobody chose the one in its
    /// place. Only the first list opens on its first program.
    fn fill(&mut self, mut all: Vec<Program>, ctx: &mut Ctx) {
        let keep = self.selected().map(|p| p.target.clone());
        let first = self.all.is_empty() && !self.opened && !all.is_empty();
        sort(&mut all, self.order);
        self.list.rows = (all.iter())
            .map(|p| {
                let icon = (p.icon.as_deref())
                    .and_then(|n| ctx.icons.get(n, 16))
                    .or_else(|| ctx.icons.get("application-x-executable", 16));
                row(p, icon.map(Rc::new))
            })
            .collect();
        self.list.note = (all.is_empty())
            .then(|| unread_note(&self.unread).unwrap_or_else(|| tr!("programs-none")));
        self.list.sort = Some(self.order);
        let at = match keep {
            Some(k) => all.iter().position(|p| p.target == k),
            None => first.then_some(0),
        };
        self.all = all;
        let lay = listview::layout(&self.list, self.list_rect(), &ctx.theme.controls());
        self.list.clamp_top(self.list.slots().saturating_sub(1));
        self.list.select(at, &lay);
    }

    /// Selects none where no name fits, as nobody chose the first.
    fn select_found(&mut self, name: &str, cm: &ControlMetrics) {
        let at = self.all.iter().position(|p| word_starts(name, &p.name));
        let lay = listview::layout(&self.list, self.list_rect(), cm);
        self.list.select(at, &lay);
        self.focus_list(true);
    }

    fn focus_list(&mut self, on: bool) {
        self.list_focus = on;
        self.list.focus_ring = on;
        if on {
            self.form.set_focus(None);
        }
    }

    fn list_key(&mut self, key: &form::Key, cm: &ControlMetrics) -> Option<Took> {
        if let form::Key::Tab { back } = *key {
            let on_form = self.form.tab_beside_list(back);
            self.focus_list(!on_form);
            return Some(Took::Moved);
        }
        if !self.list_focus {
            return None;
        }
        let lay = listview::layout(&self.list, self.list_rect(), cm);
        self.list.key(key, &lay, false)
    }

    fn list_input(&mut self, ev: &Event, ctx: &mut Ctx) -> Option<Took> {
        let cm = ctx.theme.controls();
        let input = match *ev {
            Event::Key(ref k) => return self.list_key(&dialog_key(k)?, &cm),
            _ => list_input(ev)?,
        };
        let rect = self.list_rect();
        let lay = listview::layout(&self.list, rect, &cm);
        if let Input::Press(x, y) = input
            && let Hit::Header(column) = self.list.hit(&lay, x, y)
        {
            let up = self.order != (column, true);
            self.order = (column, up);
            self.fill(self.all.clone(), ctx);
            return Some(Took::Moved);
        }
        let took = self.list.pointer(input, &lay, rect, true)?;
        if matches!(input, Input::Press(..)) {
            self.focus_list(true);
        }
        Some(took)
    }

    fn uninstall(&mut self) -> Reply {
        let Some(p) = self.selected() else {
            return Reply::none();
        };
        let mut argv: Vec<OsString> = vec!["reprise-updates".into(), "--uninstall".into()];
        argv.extend(p.target.iter().map(OsString::from));
        self.opened = true;
        Reply { spawn: vec![argv], spawn_app: AppId::new("reprise-install"), ..Reply::redraw() }
    }

    fn open_menu(&mut self, (x, y): (i32, i32), ctx: &Ctx, by_keyboard: bool) -> Reply {
        let rows = vec![(item(&tr!("programs-uninstall"), true), Some(()))];
        self.menu = Popup::open(rows, x, y, ctx, by_keyboard);
        Reply::redraw()
    }

    fn dispatch(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        match ctxmenu::event(&mut self.menu, &ev, ctx) {
            Menu::Passed => {}
            Menu::Taken(reply) => return *reply,
            Menu::Closed => return Reply::redraw(),
            Menu::Chosen(()) => return self.uninstall(),
        }
        match ev {
            Event::Wake => {
                if let Some(found) = self.found.as_ref().and_then(|f| f.try_recv().ok()) {
                    self.found = None;
                    self.unread = found.unread;
                    self.fill(found.programs, ctx);
                }
                let mut raised = None;
                while let Some(r) = self.again.as_ref().and_then(instance::Requests::next) {
                    raised = Some((MAIN, r.handoff));
                    if let Some((_, name)) = r.action {
                        self.find = name.into_iter().next();
                    }
                }
                if self.found.is_none()
                    && let Some(name) = self.find.take()
                {
                    self.select_found(&name, &ctx.theme.controls());
                }
                return Reply { activate: raised, ..Reply::redraw() };
            }
            Event::Focus(true) if self.opened => {
                self.read();
                return Reply::redraw();
            }
            Event::CloseRequest => return Reply::quit(),
            Event::Pointer(PointerInput::Press { x, y, button: BTN_RIGHT, .. })
                if self.list_rect().contains(x, y) =>
            {
                let lay = listview::layout(&self.list, self.list_rect(), &ctx.theme.controls());
                let Hit::Row(row) = self.list.hit(&lay, x, y) else {
                    return Reply::none();
                };
                self.list.select(Some(row), &lay);
                self.focus_list(true);
                return self.open_menu((x, y), ctx, false);
            }
            Event::Key(ref k)
                if self.list_focus
                    && self.selected().is_some()
                    && editmenu::opens(k.sym, k.mods.shift) =>
            {
                let lay = listview::layout(&self.list, self.list_rect(), &ctx.theme.controls());
                return self.open_menu(self.list.menu_anchor(&lay), ctx, true);
            }
            _ => {}
        }
        let r = self.list_rect();
        if let Event::Pointer(PointerInput::Scroll { x, y, rows }) = ev
            && r.contains(x, y)
        {
            return wheel(&mut self.list, rows, r, &ctx.theme.controls());
        }
        let twice = match ev {
            Event::Pointer(PointerInput::Press { x, y, button: BTN_LEFT, time, .. }) => {
                let lay = listview::layout(&self.list, r, &ctx.theme.controls());
                let hit = self.list.hit(&lay, x, y);
                self.list.activated(hit, ctx.theme.metrics.click(x, y, time)).is_some()
            }
            _ => false,
        };
        if let Some(took) = self.list_input(&ev, ctx) {
            if twice {
                return self.uninstall();
            }
            return match took {
                Took::Same => Reply::none(),
                _ => Reply::redraw(),
            };
        }
        let Some(ev) = form_input(&mut self.form, &ev, ctx) else {
            return Reply::none();
        };
        if self.form.focus().is_some() {
            self.focus_list(false);
        }
        match ev {
            form::Event::Pressed(ACT) | form::Event::Default => self.uninstall(),
            form::Event::Pressed(CLOSE) | form::Event::Cancel => Reply::quit(),
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    /// The names get the room the other columns leave beside the scroll bar.
    fn sync(&mut self, ctx: &Ctx) {
        let forms = ctx.forms();
        let paint = forms.paint();
        let on = self.selected().is_some();
        if self.form.units() != paint.text || self.form.can_focus(ACT) != on {
            let focus = self.form.focus().map(|i| self.form.items[i].id);
            let mut form = form(on);
            form.drawn_with(&paint);
            form.set_focus(None);
            if let Some(id) = focus {
                form.focus_id(id);
            }
            self.form = form;
            if focus.is_some() && self.form.focus().is_none() {
                self.focus_list(true);
            }
        }
        let room = self.list.beside_bar(self.list_rect(), &ctx.theme.controls());
        self.list.fit(NAME, room, &ctx.text, &paint, forms.fonts.size_px);
        let more = unread_note(&self.unread).unwrap_or_else(|| tr!("programs-more"));
        self.form.set_text("more", &more);
    }
}

impl App for ProgramList {
    fn title(&self) -> String {
        tr!("programs-title")
    }

    fn app_id(&self) -> String {
        "reprise.uninstall".into()
    }

    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        ctx.form_units().size(CLIENT)
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        if let Some(again) = &self.again {
            again.wake_with(waker.waking());
            waker.wake();
        }
        self.waker = Some(waker);
        self.read();
        repriseapp::Start::Continue
    }

    fn event(&mut self, _win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let motion = match ev {
            Event::Pointer(PointerInput::Motion { x, y }) => Some((x, y)),
            _ => None,
        };
        if matches!(ev, Event::Pointer(PointerInput::Leave)) {
            self.list.tip = None;
        }
        self.sync(ctx);
        let mut reply = self.dispatch(ev, ctx);
        reply.tick |= self.list.thumb.ticking();
        self.sync(ctx);
        if let Some((x, y)) = motion {
            let lay = listview::layout(&self.list, self.list_rect(), &ctx.theme.controls());
            reply.pointer = self.list.shape(&lay, x, y);
            let px = ctx.theme.fonts.size_px;
            reply.redraw |= self.list.rest_at(&lay, x, y, &ctx.text, px);
        }
        reply
    }

    fn draw(&mut self, _win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.sync(ctx);
        oneshot::draw_form(c, &self.form, ctx);
        let lay = listview::layout(&self.list, self.list_rect(), &ctx.theme.controls());
        let paint = self.form.on_content(&ctx.theme.paint());
        let px = ctx.theme.fonts.size_px;
        listview::draw(c, &ctx.text, &paint, &self.list, &lay, None, px);
    }
}

impl repriseapp::Extended for ProgramList {
    fn fixed(&self) -> bool {
        true
    }

    fn caption(&self, _win: WinId) -> Caption {
        Caption::Fixed
    }

    fn reader_form(&mut self, _win: WinId) -> Option<ReaderForm<'_>> {
        Some(ReaderForm::Form(DropForm { form: &mut self.form, px: None }))
    }

    fn popup(&mut self, _win: WinId, _ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        self.menu.as_ref()?;
        Some(Box::new(&mut self.menu))
    }

    fn access(&mut self, _win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let px = ctx.forms().fonts.size_px;
        let focus = self.form.access(tree, ROOT, &ctx.text, px);
        let lay = listview::layout(&self.list, self.list_rect(), &ctx.theme.controls());
        let row = (self.list).access(&lay, tree, ROOT, "programs", &tr!("programs-list"));
        let menu = self.menu.as_ref().map(|m| m.access(tree, ROOT));
        if let Some(f) = menu.or(if self.list_focus { Some(row) } else { focus }) {
            tree.set_focus(f);
        }
    }

    fn reader(&mut self, _win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        match act {
            repriseapp::Reader::Reveal { row, .. } => {
                let lay = listview::layout(&self.list, self.list_rect(), &ctx.theme.controls());
                self.list.reveal(row, &lay)
            }
            repriseapp::Reader::Select { .. } => false,
            repriseapp::Reader::Focus((x, y)) => {
                let px = ctx.forms().fonts.size_px;
                let moved = self.form.focus_at(x, y, &ctx.text, px) != form::Event::None;
                if moved {
                    self.focus_list(false);
                }
                moved
            }
        }
    }
}

/// None when an open list came forward in its place.
fn opened(find: Option<String>) -> Option<ProgramList> {
    let action = find.clone().map(|name| (FIND_ACTION.to_string(), vec![name]));
    let again = match instance::claim_live(BUS_NAME, action, RAISE_WAIT) {
        Claim::First(r) => Some(r),
        Claim::Handed => return None,
        Claim::Alone => None,
    };
    Some(ProgramList { again, find, ..ProgramList::new() })
}

pub fn main(find: Option<String>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    if let Some(list) = opened(find) {
        repriseapp::run(Box::new(list)).unwrap_or_else(|e| e.exit());
    }
}

#[cfg(test)]
mod tests {
    use reprisekit::interface::Interface;
    use reprisekit::textedit::keysym;
    use reprisekit::theme::Theme;

    use super::*;

    #[test]
    fn a_second_start_brings_the_open_list_forward() {
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        let bus = reprisebus::testbus::bus_with_no_services();
        // SAFETY: this process runs this test alone, and no other thread reads the environment.
        unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.1) };
        let mut ctx = ctx(Theme::default(), 100);
        let mut list = opened(Some("hex".into())).expect("the first start opens it");
        came(&mut list, some(), &mut ctx);
        assert_eq!(chosen(&list), Some("hexyl"));
        let second = async |name: &str| {
            let conn = reprisebus::testbus::connect(&bus.1).await;
            let token = ("activation-token", zbus::Variant::from("t"));
            let data = std::collections::HashMap::from([token]);
            let app = Some("org.freedesktop.Application");
            let find = (FIND_ACTION, vec![zbus::Variant::from(name)], data);
            conn.call_method(Some(BUS_NAME), "/org/reprise/Uninstall", app, "ActivateAction", &find)
                .await
        };
        for (name, found) in [("putty", Some("PuTTY")), ("gimp", None)] {
            zbus::block_on(second(name)).unwrap();
            let reply = list.event(MAIN, Event::Wake, &mut ctx);
            let (win, handoff) = reply.activate.expect("the window comes forward");
            assert_eq!((win, handoff.token.as_deref()), (MAIN, Some("t")));
            assert_eq!(chosen(&list), found);
        }
    }

    /// `theme` at the text size `pct`, as the host hands it to a program.
    fn ctx(theme: Theme, pct: u32) -> Ctx {
        let theme = theme.with_text_size(pct);
        let text = reprisekit::text::TextRenderer::load(&theme.fonts).into();
        let icons = reprisekit::icontheme::IconTheme::load("test", &[]);
        let icons = reprisekit::icontheme::IconCache::new(icons);
        Ctx::new(theme, text, icons, repriseapp::waker()).with_size(CLIENT).with_text_size(pct)
    }

    fn posted(found: Listed) -> Receiver<Listed> {
        let (poster, rx) = repriseapp::Poster::channel(repriseapp::waker());
        poster.post(found);
        rx
    }

    #[test]
    fn a_program_s_menu_and_a_double_click_uninstall_it() {
        let mut ctx = ctx(Theme::default(), 100);
        let mut app = ProgramList::new();
        came(&mut app, some(), &mut ctx);
        let lay = listview::layout(&app.list, app.list_rect(), &ctx.theme.controls());
        let key = |sym| {
            let mods = repriseapp::Mods::default();
            Event::Key(repriseapp::KeyInput { sym, utf8: None, mods, edit: None })
        };
        press(&mut app, BTN_RIGHT, (lay.body.x + 9, lay.body.y + lay.row_h() + 2), &mut ctx);
        assert!(app.menu.is_some());
        app.event(repriseapp::MAIN, key(keysym::DOWN), &mut ctx);
        let reply = app.event(repriseapp::MAIN, key(keysym::RETURN), &mut ctx);
        assert_eq!(reply.spawn, [["reprise-updates", "--uninstall", "--package", "hexyl"]]);
        app.event(repriseapp::MAIN, key(keysym::MENU), &mut ctx);
        assert!(app.menu.is_some());
        app.event(repriseapp::MAIN, key(keysym::ESCAPE), &mut ctx);
        let editor = (lay.body.x + 9, lay.body.y + 2);
        assert!(press(&mut app, BTN_LEFT, editor, &mut ctx).spawn.is_empty());
        let reply = press(&mut app, BTN_LEFT, editor, &mut ctx);
        assert_eq!(reply.spawn, [["reprise-updates", "--uninstall", "--package", "Editor"]]);
    }

    fn came(app: &mut ProgramList, all: Vec<Program>, ctx: &mut Ctx) {
        app.found = Some(posted(Listed { programs: all, unread: BTreeSet::new() }));
        app.event(repriseapp::MAIN, Event::Wake, ctx);
    }

    fn press(app: &mut ProgramList, button: u32, (x, y): (i32, i32), ctx: &mut Ctx) -> Reply {
        let press = PointerInput::Press { x, y, button, time: 0, mods: Default::default() };
        app.event(repriseapp::MAIN, Event::Pointer(press), ctx)
    }

    fn title(app: &ProgramList, i: usize, ctx: &Ctx) -> (i32, i32) {
        let lay = listview::layout(&app.list, app.list_rect(), &ctx.theme.controls());
        let left: i32 = app.list.columns[..i].iter().map(|c| lay.col_w(c)).sum();
        let x = lay.header.x + left + lay.col_w(&app.list.columns[i]) / 2;
        (x, lay.header.y + lay.header.height / 2)
    }

    fn chosen(app: &ProgramList) -> Option<&str> {
        app.selected().map(|p| p.name.as_str())
    }

    fn program(name: &str, kind: Kind, size: Option<u64>) -> Program {
        Program {
            name: name.into(),
            kind,
            size,
            icon: None,
            target: vec!["--package".into(), name.into()],
        }
    }

    fn some() -> Vec<Program> {
        vec![
            program("hexyl", Kind::Command, Some(2 << 20)),
            program("Editor", Kind::Program, Some(9 << 20)),
            program("PuTTY", Kind::Wine, None),
        ]
    }

    fn names(all: &[Program]) -> Vec<&str> {
        all.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn the_wheel_moves_the_programs_and_draws_the_rest_as_a_whole_frame_does() {
        let mut ctx = ctx(Theme::default(), 100);
        let mut app = ProgramList::new();
        let all = (0..90).map(|i| program(&format!("gjar{i}"), Kind::Program, Some(i << 20)));
        came(&mut app, all.collect(), &mut ctx);
        let r = app.list_rect();
        let at = (r.x + 60, r.y + 100);
        let moved = repriseapp::check_wheel_for_tests(&mut app, MAIN, at, &mut ctx);
        assert!(moved >= 12, "{moved} turns");
    }

    #[test]
    fn a_title_sorts_the_programs_by_its_column() {
        let mut all = some();
        sort(&mut all, (NAME, true));
        assert_eq!(names(&all), ["Editor", "hexyl", "PuTTY"]);
        sort(&mut all, (SIZE, false));
        assert_eq!(names(&all), ["Editor", "hexyl", "PuTTY"]);
        sort(&mut all, (SIZE, true));
        assert_eq!(names(&all), ["PuTTY", "hexyl", "Editor"]);
    }

    #[test]
    fn the_window_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let mut unread = form(true);
            let every = [Source::Packages, Source::Flatpak, Source::Snap].into();
            unread.set_text("more", &unread_note(&every).unwrap());
            vec![
                ("selected".to_string(), form(true)),
                ("none selected".to_string(), form(false)),
                ("no source read".to_string(), unread),
            ]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn uninstall_opens_the_sheet_for_the_selected_program_and_the_list_then_reads_again() {
        let mut ctx = ctx(Theme::default(), 100);
        let mut app = ProgramList::new();
        assert!(app.uninstall().spawn.is_empty(), "nothing is read yet");
        app.fill(some(), &mut ctx);
        app.sync(&ctx);
        assert!(app.form.can_focus(ACT));
        app.list.selection.set_only(Some(1));
        let reply = app.uninstall();
        assert_eq!(reply.spawn, [["reprise-updates", "--uninstall", "--package", "hexyl"]]);
        assert!(app.opened && !reply.quit);
        app.fill(vec![program("hexyl", Kind::Command, None)], &mut ctx);
        assert_eq!(app.selected().unwrap().name, "hexyl");
        app.fill(Vec::new(), &mut ctx);
        app.sync(&ctx);
        assert!(!app.form.can_focus(ACT) && app.list.note.is_some());
    }

    #[test]
    fn a_source_that_did_not_answer_is_named_under_the_list_and_in_an_empty_one() {
        let mut ctx = ctx(Theme::default(), 100);
        let snaps = "Missing here, because Reprise could not read them: snaps.";
        let (more, none) = (tr!("programs-more"), tr!("programs-none"));
        for (programs, unread, line, note) in [
            (some(), None, &*more, None),
            (some(), Some(Source::Snap), snaps, None),
            (Vec::new(), None, &more, Some(&*none)),
            (Vec::new(), Some(Source::Snap), snaps, Some(snaps)),
        ] {
            let mut app = ProgramList::new();
            let unread = unread.into_iter().collect();
            app.found = Some(posted(Listed { programs, unread }));
            app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
            assert_eq!(app.form.label("more").unwrap(), line);
            assert_eq!(app.list.note.as_deref(), note);
        }
    }

    #[test]
    fn a_name_typed_with_a_space_chooses_the_program_it_names() {
        let mut ctx = ctx(Theme::default(), 100);
        let mut app = ProgramList::new();
        let suite = ["LibreOffice", "LibreOffice Base", "LibreOffice Calc"];
        let all = suite.map(|n| program(n, Kind::Command, None)).into();
        came(&mut app, all, &mut ctx);
        app.focus_list(true);
        for c in "libreoffice c".chars() {
            let key = match c {
                ' ' => form::Key::Space,
                c => form::Key::Char(c),
            };
            app.list_key(&key, &ctx.theme.controls());
        }
        assert_eq!(chosen(&app), Some("LibreOffice Calc"));
    }

    #[test]
    fn a_click_on_a_title_keeps_the_chosen_program() {
        let mut ctx = ctx(Theme::default(), 100);
        for name in ["hexyl", "Editor", "PuTTY"] {
            let mut app = ProgramList::new();
            came(&mut app, some(), &mut ctx);
            assert_eq!(chosen(&app), Some("Editor"), "the list opens on its first");
            let at = names(&app.all).iter().position(|n| *n == name);
            app.list.selection.set_only(at);
            for column in [KIND, KIND, SIZE, SIZE, NAME, NAME] {
                let before = app.order;
                let at = title(&app, column, &ctx);
                press(&mut app, BTN_LEFT, at, &mut ctx);
                assert_ne!(app.order, before, "it sorted");
                assert_eq!(chosen(&app), Some(name), "by {:?}", app.order);
            }
            let spawn = app.uninstall().spawn;
            assert_eq!(spawn, [["reprise-updates", "--uninstall", "--package", name]]);
        }
    }

    #[test]
    fn reading_again_keeps_the_chosen_program_and_chooses_no_other_when_it_went() {
        let mut ctx = ctx(Theme::default(), 100);
        let mut app = ProgramList::new();
        came(&mut app, some(), &mut ctx);
        let at = title(&app, SIZE, &ctx);
        press(&mut app, BTN_LEFT, at, &mut ctx);
        app.list.selection.set_only(Some(1));
        assert_eq!(chosen(&app), Some("hexyl"));
        app.uninstall();
        app.form.focus_id(ACT);
        app.focus_list(false);
        let mut more = some();
        more.push(program("acpi", Kind::Command, Some(1 << 10)));
        came(&mut app, more, &mut ctx);
        assert_eq!(names(&app.all), ["PuTTY", "acpi", "hexyl", "Editor"]);
        assert_eq!(chosen(&app), Some("hexyl"));
        assert!(!app.list_focus);
        let mut left = some();
        left.remove(0);
        for _ in 0..2 {
            came(&mut app, left.clone(), &mut ctx);
            assert_eq!(chosen(&app), None);
            assert!(!app.form.can_focus(ACT) && app.list_focus);
            assert!(app.uninstall().spawn.is_empty());
        }
        let at = title(&app, NAME, &ctx);
        press(&mut app, BTN_LEFT, at, &mut ctx);
        assert_eq!(chosen(&app), None, "sorting chooses nothing");
    }

    #[test]
    fn the_columns_fit_beside_the_scroll_bar_in_every_look() {
        let many: Vec<Program> =
            (0..60).map(|i| program(&format!("tool-{i}"), Kind::Command, None)).collect();
        let mut unfit = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 150] {
                let mut ctx = ctx(reprisekit::interfaces::theme_for(look), pct);
                let mut app = ProgramList::new();
                came(&mut app, many.clone(), &mut ctx);
                let cm = ctx.theme.controls();
                let lay = listview::layout(&app.list, app.list_rect(), &cm);
                let at = format!("{look:?}, {pct}%");
                let sb = lay.scrollbar.expect(&at);
                if pct == 100 {
                    let down = (sb.x + 3, sb.bottom() - 3);
                    let main = repriseapp::MAIN;
                    repriseapp::hold_arrow_for_tests(&mut app, main, down, &mut ctx, |a| {
                        a.list.top
                    });
                }
                let room = lay.body.width - lay.total_w;
                if lay.hscroll.is_some() || !(0..3).contains(&room) {
                    unfit.push(format!("{at}: {room} px left"));
                }
                app.list.resize_column(KIND, 200);
                app.event(repriseapp::MAIN, Event::Focus(true), &mut ctx);
                assert_eq!(app.list.columns[KIND].width, 200, "{at}: dragged wider");
            }
        }
        assert!(unfit.is_empty(), "{unfit:?}");
    }

    #[test]
    fn every_target_the_list_hands_over_is_one_the_sheet_takes() {
        use crate::installer::{Target, target};
        let sheet = |words: &[&str]| {
            let args: Vec<_> =
                (std::iter::once(&"--uninstall").chain(words)).map(OsString::from).collect();
            target(&args)
        };
        let reference = "org.example.App/x86_64/stable";
        for (words, want) in [
            (&["--package", "hexyl"][..], Target::Package("hexyl".into())),
            (&["--snap", "k"], Target::Snap("k".into())),
            (&["--flatpak=user", reference], Target::Flatpak(Installation::User, reference.into())),
            (
                &["--flatpak=system", reference],
                Target::Flatpak(Installation::System, reference.into()),
            ),
            (
                &["--wine", "/home/user/.wine", "{AB}"],
                Target::Wine("/home/user/.wine".into(), "{AB}".into()),
            ),
            (&["/a/x.desktop"], Target::Uninstall("/a/x.desktop".into())),
        ] {
            assert_eq!(sheet(words), Some(want), "{words:?}");
        }
        assert_eq!(sheet(&["--other", "x"]), None);
        assert_eq!(sheet(&[]), None);
    }
}
