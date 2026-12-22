use repriseapp::keys::AltArm;
use repriseapp::{BTN_LEFT, BTN_RIGHT, Ctx, KeyInput};
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::listview::{self, Column};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::menubar::{self, Action, Bar, Key};
use reprisekit::controls::shellview::size_text;
use reprisekit::controls::statusbar::{self, Panel, StatusBar};
use reprisekit::look::Paint;
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::keysym;
use reprisekit::tr;

use crate::cups::{self, Job, JobOp, JobState, PrinterState, Snapshot};
use repriseapp::ctxmenu::{Popup, Step, item};
use repriseapp::detailslist::{List, Press};
use repriseapp::print::login_name;

pub const CLIENT: (i32, i32) = (640, 300);

const DOC_W: i32 = 220;
const STATUS_W: i32 = 80;
const OWNER_W: i32 = 90;
const PAGES_W: i32 = 50;
const SIZE_W: i32 = 70;
const SUBMITTED_W: i32 = CLIENT.0 - (DOC_W + STATUS_W + OWNER_W + PAGES_W + SIZE_W);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Close,
    Job(i32, JobOp),
    SetDefault,
    Pause,
    Resume,
    CancelAll,
    Sharing,
    Properties,
}

pub fn cells(j: &Job, is_12h: bool) -> Vec<String> {
    vec![
        if j.name.is_empty() {
            tr!("queue-untitled")
        } else {
            j.name.clone()
        },
        j.status_word(),
        j.owner.clone(),
        if j.pages > 0 {
            j.pages.to_string()
        } else {
            String::new()
        },
        if j.k_octets > 0 {
            size_text(j.k_octets as u64 * 1024)
        } else {
            String::new()
        },
        if j.created > 0 {
            reprisefs::listing::date_text(j.created, is_12h)
        } else {
            String::new()
        },
    ]
}

/// Document `j`'s menu, greyed without one, every row shielded when changing it `asks`.
fn document_rows(j: Option<&Job>, asks: bool) -> Vec<(MenuItem, Option<Outcome>)> {
    let state = j.map(|j| j.state);
    let id = j.map_or(0, |j| j.id);
    let can_pause = matches!(state, Some(JobState::Pending | JobState::Printing));
    let can_resume = state == Some(JobState::Held);
    let can_restart = j.is_some_and(Job::restartable);
    let live = j.is_some();
    let cancel = j.map_or(JobOp::Cancel, cancel_op);
    let row = |label: &str, on: bool, op: JobOp| {
        let row = item(label, on).shield(asks);
        (row, on.then_some(Outcome::Job(id, op)))
    };
    vec![
        row(&tr!("queue-pause"), can_pause, JobOp::Pause),
        row(&tr!("queue-resume"), can_resume, JobOp::Resume),
        row(&tr!("queue-restart"), can_restart, JobOp::Restart),
        row(&tr!("queue-cancel"), live, cancel),
    ]
}

/// A finished job leaves the queue only when cupsd purges it.
fn cancel_op(j: &Job) -> JobOp {
    if j.state.done() {
        JobOp::Remove
    } else {
        JobOp::Cancel
    }
}

pub struct Queue {
    pub printer: String,
    pub icon: Option<std::rc::Rc<Canvas>>,
    pub list: List,
    ids: Vec<i32>,
    jobs: Vec<Job>,
    bar: Bar,
    acts: [Vec<Option<Outcome>>; 2],
    popup: Option<Popup<Outcome>>,
    pub alt_arm: AltArm,
    status: String,
    is_12h: bool,
    /// Which menu rows ask for an administrator ([`Queue::shield`]).
    prompts: cups::Prompts,
    /// The menu bar's rows waited for its open menu to close ([`Queue::freshen`]).
    stale: bool,
    /// The login name, whose own documents change without a password.
    user: String,
}

impl Queue {
    /// The open menu (the bar's or the context menu), for the host's popups.
    pub fn popup(&mut self) -> Box<dyn Hosted + '_> {
        match self.bar.open {
            Some(_) => Box::new(&mut self.bar),
            None => Box::new(&mut self.popup),
        }
    }

    pub fn new(printer: &str) -> Queue {
        let mut q = Queue {
            printer: printer.into(),
            icon: None,
            list: List::new(vec![
                Column::new(&tr!("queue-column-document"), DOC_W),
                Column::new(&tr!("queue-column-status"), STATUS_W),
                Column::new(&tr!("queue-column-owner"), OWNER_W),
                Column::new(&tr!("queue-column-pages"), PAGES_W),
                Column::new(&tr!("queue-column-size"), SIZE_W),
                Column::new(&tr!("queue-column-submitted"), SUBMITTED_W),
            ]),
            ids: Vec::new(),
            jobs: Vec::new(),
            bar: Bar::new(Vec::<(&str, _)>::new()),
            acts: [Vec::new(), Vec::new()],
            popup: None,
            alt_arm: AltArm::default(),
            status: String::new(),
            is_12h: reprisefs::locale::is_12h(),
            prompts: cups::Prompts::default(),
            stale: false,
            user: login_name(),
        };
        q.refresh(&Snapshot::default());
        q
    }

    pub fn title(&self, s: &Snapshot) -> String {
        match s.printer(&self.printer) {
            Some(p) if p.state != PrinterState::Idle || !p.accepting => {
                format!("{} - {}", self.printer, p.status_word())
            }
            _ => self.printer.clone(),
        }
    }

    fn selected_job(&self) -> Option<&Job> {
        self.list.selected().and_then(|i| self.jobs.get(i))
    }

    pub fn refresh(&mut self, s: &Snapshot) {
        let keep = self.selected_job().map(|j| j.id);
        self.jobs = s.queue_of(&self.printer);
        self.ids = self.jobs.iter().map(|j| j.id).collect();
        self.list.view.rows = self
            .jobs
            .iter()
            .map(|j| listview::Row {
                icon: self.icon.clone(),
                cells: cells(j, self.is_12h),
            })
            .collect();
        let at = keep.and_then(|k| self.ids.iter().position(|i| *i == k));
        self.list.view.selection.set_only(at);
        let n = self.jobs.len();
        self.list.view.top = self.list.view.top.min(n.saturating_sub(1));
        self.status = tr!("queue-status", count = n);
        self.set_menus(s);
    }

    /// The rows of document `j`'s menu.
    fn rows_of(&self, j: Option<&Job>) -> Vec<(MenuItem, Option<Outcome>)> {
        document_rows(j, j.is_some_and(|j| self.prompts.for_job(j, &self.user)))
    }

    /// Shields the menu rows that `prompts` says ask for an administrator.
    pub fn shield(&mut self, prompts: cups::Prompts, s: &Snapshot) {
        self.prompts = prompts;
        self.set_menus(s);
    }

    /// Rebuilds the menu bar's rows when they changed while a menu was open. Called before each
    /// event, so a menu opens with the rows of now however the last one closed.
    pub fn freshen(&mut self, s: &Snapshot) {
        if self.stale {
            self.set_menus(s);
        }
    }

    fn set_menus(&mut self, s: &Snapshot) {
        self.stale = self.bar.open.is_some();
        if self.stale {
            return;
        }
        let p = s.printer(&self.printer);
        let stopped = p.is_some_and(|p| p.state == PrinterState::Stopped);
        let is_default = s.default.as_deref() == Some(self.printer.as_str());
        let pr = self.prompts.for_queue(&self.jobs, &self.user);
        let printer_rows: Vec<(MenuItem, Option<Outcome>)> = vec![
            (
                item(&tr!("queue-set-default"), !is_default).shield(pr.set_default),
                (!is_default).then_some(Outcome::SetDefault),
            ),
            if stopped {
                (
                    item(&tr!("queue-resume-printing"), true).shield(pr.any),
                    Some(Outcome::Resume),
                )
            } else {
                (
                    item(&tr!("queue-pause-printing"), true).shield(pr.any),
                    Some(Outcome::Pause),
                )
            },
            (
                item(&tr!("queue-cancel-all"), !self.jobs.is_empty()).shield(pr.cancel_all),
                (!self.jobs.is_empty()).then_some(Outcome::CancelAll),
            ),
            (item(&tr!("queue-sharing"), true), Some(Outcome::Sharing)),
            (MenuItem::Separator, None),
            (
                item(&tr!("queue-properties"), true),
                Some(Outcome::Properties),
            ),
            (MenuItem::Separator, None),
            (item(&tr!("queue-close"), true), Some(Outcome::Close)),
        ];
        let doc_rows = self.rows_of(self.selected_job());
        let (pm, pa): (Vec<_>, Vec<_>) = printer_rows.into_iter().unzip();
        let (dm, da): (Vec<_>, Vec<_>) = doc_rows.into_iter().unzip();
        let keep = (self.bar.active, self.bar.underline, self.bar.hot);
        self.bar = Bar::new(vec![("&Printer", pm), ("&Document", dm)]);
        (self.bar.active, self.bar.underline, self.bar.hot) = keep;
        self.acts = [pa, da];
    }

    fn bar_layout(&self, ctx: &Ctx) -> menubar::Layout {
        self.bar
            .layout(
                &ctx.text,
                ctx.theme.fonts.size_px,
                Rect::new(0, 0, ctx.size.0, ctx.size.1),
                &ctx.theme.controls(),
            )
            .reaching(ctx.menu_within())
    }

    fn status_bar(&self, ctx: &Ctx) -> (StatusBar, Rect) {
        let bar = StatusBar {
            panels: vec![Panel {
                text: self.status.clone(),
                width: 0,
                pad: statusbar::EXPLORER_TEXT_PAD,
                icon: None,
            }],
            grip: true,
            slider: None,
        };
        let h = statusbar::height(&ctx.theme.controls());
        (bar, Rect::new(0, ctx.size.1 - h, ctx.size.0, h))
    }

    fn list_rect(&self, ctx: &Ctx) -> Rect {
        let top = menubar::bar_h(&ctx.theme.controls()) + 1;
        let h = statusbar::height(&ctx.theme.controls());
        Rect::new(0, top, ctx.size.0, (ctx.size.1 - top - h).max(1))
    }

    pub fn fit_columns(&mut self, ctx: &Ctx) {
        let r = self.list_rect(ctx);
        self.list.fit_last(r, ctx);
        self.list.follow(r, ctx);
    }

    fn chosen(&mut self, title: usize, row: usize, s: &Snapshot) -> Outcome {
        let out = self
            .acts
            .get(title)
            .and_then(|a| a.get(row).cloned())
            .flatten()
            .unwrap_or(Outcome::Redraw);
        self.set_menus(s);
        out
    }

    fn popup_step(&mut self, step: Step<Outcome>) -> Outcome {
        match step {
            Step::Chosen(a) => {
                self.popup = None;
                a.unwrap_or(Outcome::Redraw)
            }
            Step::Closed => {
                self.popup = None;
                Outcome::Redraw
            }
            Step::Redraw => Outcome::Redraw,
            Step::None => Outcome::None,
        }
    }

    pub fn on_grip(&self, x: i32, y: i32, ctx: &Ctx) -> bool {
        let (sb, r) = self.status_bar(ctx);
        statusbar::hit_grip(&sb, r, x, y)
    }

    pub fn press(&mut self, at: Click, button: u32, s: &Snapshot, ctx: &Ctx) -> Outcome {
        let (x, y) = (at.x, at.y);
        self.alt_arm.interrupt();
        if let Some(p) = self.popup.as_mut() {
            let step = p.press(x, y, ctx);
            return self.popup_step(step);
        }
        let lay = self.bar_layout(ctx);
        let px = ctx.theme.fonts.size_px;
        if button == BTN_LEFT {
            match self.bar.press(x, y, &lay, &ctx.text, &ctx.theme, px) {
                Action::Chosen { title, row, .. } => return self.chosen(title, row, s),
                Action::Redraw => return Outcome::Redraw,
                Action::Passed => {
                    return match self.press(at, button, s, ctx) {
                        Outcome::None => Outcome::Redraw,
                        out => out,
                    };
                }
                Action::Ignored => {}
            }
        }
        let r = self.list_rect(ctx);
        if !r.contains(x, y) {
            return Outcome::None;
        }
        let press = self.list.press(at, button, r, ctx);
        self.set_menus(s);
        match press {
            Press::Row(i) if button == BTN_RIGHT => {
                let rows = self.rows_of(self.jobs.get(i));
                self.popup = Popup::open(rows, x, y, ctx, false);
                Outcome::Redraw
            }
            Press::Row(_)
            | Press::Activate(_)
            | Press::Background
            | Press::Column(_)
            | Press::Redraw => Outcome::Redraw,
            Press::None => Outcome::None,
        }
    }

    pub fn motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> Outcome {
        if let Some(p) = self.popup.as_mut() {
            return redraw(p.motion(x, y, ctx));
        }
        let lay = self.bar_layout(ctx);
        if self.bar.open.is_some() {
            let px = ctx.theme.fonts.size_px;
            self.bar.motion(x, y, &lay, &ctx.text, &ctx.theme, px);
            return Outcome::Redraw;
        }
        let title = self.bar.hover(x, y, &lay) && ctx.styled();
        let r = self.list_rect(ctx);
        redraw(self.list.motion(x, y, r, ctx) || title)
    }

    pub fn release(&mut self, ctx: &Ctx) -> Outcome {
        redraw(self.list.release(ctx).redraw)
    }

    /// The window lost the keyboard: the menu bar leaves keyboard mode.
    pub fn blur(&mut self) -> Outcome {
        let lit = self.bar.is_active();
        self.bar.close();
        redraw(lit)
    }

    pub fn leave(&mut self, ctx: &Ctx) -> Outcome {
        let title = self.bar.leave() && ctx.styled();
        redraw(self.list.leave(ctx) || title)
    }

    pub fn wheel(&mut self, rows: i32, ctx: &Ctx) -> Outcome {
        let r = self.list_rect(ctx);
        redraw(self.list.wheel(rows, r, ctx))
    }

    pub fn wheel_across(&mut self, cols: i32, ctx: &Ctx) -> Outcome {
        let r = self.list_rect(ctx);
        redraw(self.list.wheel_across(cols, r, ctx))
    }

    pub fn key(&mut self, k: &KeyInput, s: &Snapshot, ctx: &Ctx) -> Outcome {
        if let Some(p) = self.popup.as_mut() {
            let step = p.key(k, ctx);
            return self.popup_step(step);
        }
        if k.sym == keysym::ALT_L || k.sym == keysym::ALT_R {
            self.alt_arm.press_alt(k.mods);
            return Outcome::None;
        }
        self.alt_arm.interrupt();
        if k.sym == keysym::MENU || (k.sym == keysym::F10 && k.mods.shift) {
            self.bar.close();
            return self.keyboard_menu(ctx);
        }
        let bar_key = Key::from_input(k.sym, k.utf8.as_deref(), k.mods.shift, k.mods.alt);
        if let Some(bk) = bar_key {
            let lay = self.bar_layout(ctx);
            let px = ctx.theme.fonts.size_px;
            match self.bar.key(bk, &lay, &ctx.text, &ctx.theme, px) {
                Action::Chosen { title, row, .. } => return self.chosen(title, row, s),
                Action::Redraw => return Outcome::Redraw,
                Action::Ignored | Action::Passed => {}
            }
        }
        let r = self.list_rect(ctx);
        if let Some(moved) = self.list.key(k, r, ctx) {
            self.set_menus(s);
            return redraw(moved);
        }
        match k.sym {
            _ if k.is_delete() => match self.selected_job() {
                Some(j) => Outcome::Job(j.id, cancel_op(j)),
                None => Outcome::None,
            },
            keysym::ESCAPE => Outcome::Close,
            _ => Outcome::None,
        }
    }

    /// Shift+F10 or the Menu key: the selected document's menu under its row, its first row picked.
    fn keyboard_menu(&mut self, ctx: &Ctx) -> Outcome {
        let (x, y) = self
            .list
            .menu_anchor(&self.list.layout(self.list_rect(ctx), ctx));
        let rows = self.rows_of(self.selected_job());
        self.popup = Popup::open(rows, x, y, ctx, true);
        Outcome::Redraw
    }

    pub fn key_up(&mut self, k: &KeyInput, ctx: &Ctx) -> Outcome {
        if k.sym != keysym::ALT_L && k.sym != keysym::ALT_R {
            self.alt_arm.interrupt();
            return Outcome::None;
        }
        if !self.alt_arm.release_alt() {
            return Outcome::None;
        }
        let lay = self.bar_layout(ctx);
        let px = ctx.theme.fonts.size_px;
        self.bar.key(Key::Activate, &lay, &ctx.text, &ctx.theme, px);
        Outcome::Redraw
    }

    pub fn draw(&self, c: &mut Canvas, ctx: &Ctx) {
        c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
        let r = self.list_rect(ctx);
        c.fill_rect(r, ctx.theme.colors.window);
        self.list.draw(c, r, ctx);
        let (sb, sr) = self.status_bar(ctx);
        let p = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        statusbar::draw(c, &ctx.text, &p, &sb, sr, ctx.theme.fonts.size_px);
        let lay = self.bar_layout(ctx);
        self.bar.draw(c, &ctx.text, &ctx.theme, &lay);
        if let Some(p) = &self.popup {
            p.draw(c, ctx);
        }
    }

    /// A reader asked to see document `row`; true when the list moved.
    pub fn reveal(&mut self, row: usize, ctx: &Ctx) -> bool {
        let r = self.list_rect(ctx);
        self.list.reveal(row, r, ctx)
    }

    pub fn access(&self, tree: &mut Tree, ctx: &Ctx) {
        let blay = self.bar_layout(ctx);
        let menus = self.bar.access(&blay, tree, ROOT);
        let r = self.list_rect(ctx);
        let lay = self.list.layout(r, ctx);
        let row = self
            .list
            .view
            .access(&lay, tree, ROOT, "documents", &tr!("queue-list"));
        let (sb, sr) = self.status_bar(ctx);
        statusbar::access(&sb, sr, ctx.theme.text, tree, ROOT);
        let popup = self.popup.as_ref().map(|p| p.access(tree, ROOT));
        tree.set_focus(popup.or(menus).unwrap_or(row));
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

    /// A press that never completes a double click.
    fn one(x: i32, y: i32) -> Click {
        Click {
            x,
            y,
            time: 0,
            double_ms: 0,
        }
    }

    const PRINTER_MENU: usize = 0;
    const DOCUMENT_MENU: usize = 1;
    use crate::cups::Printer;

    fn job(id: i32, state: JobState) -> Job {
        Job {
            id,
            printer: "Laser".into(),
            name: format!("doc{id}.pdf"),
            owner: "ann".into(),
            state,
            k_octets: 12,
            pages: 3,
            created: 0,
            completed: 0,
            preserved: false,
        }
    }

    fn snap() -> Snapshot {
        Snapshot {
            running: true,
            printers: vec![Printer {
                name: "Laser".into(),
                accepting: true,
                ..Default::default()
            }],
            default: None,
            jobs: vec![
                job(1, JobState::Printing),
                job(2, JobState::Held),
                Job {
                    printer: "Other".into(),
                    ..job(3, JobState::Pending)
                },
                job(4, JobState::Stopped),
            ],
            ..Default::default()
        }
    }

    fn ctx() -> Ctx {
        crate::tests::test_ctx(CLIENT)
    }

    fn key(sym: u32) -> KeyInput {
        KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        }
    }

    fn row_point(q: &Queue, ctx: &Ctx, i: usize) -> (i32, i32) {
        let lay = q.list.layout(q.list_rect(ctx), ctx);
        (
            lay.body.x + 20,
            lay.body.y + lay.row_h() / 2 + i as i32 * lay.row_h(),
        )
    }

    #[test]
    fn rows_are_the_printers_own_documents() {
        let mut q = Queue::new("Laser");
        q.refresh(&snap());
        assert_eq!(q.ids, [1, 2, 4]);
        assert_eq!(
            q.list.view.rows[1].cells,
            ["doc2.pdf", "Paused", "ann", "3", "12 KB", ""]
        );
        assert_eq!(q.status, "3 documents in queue");
        assert_eq!(q.title(&snap()), "Laser");
        let mut s = snap();
        s.printers[0].state = PrinterState::Stopped;
        s.printers[0].reasons = vec!["paused".into()];
        assert_eq!(q.title(&s), "Laser - Paused");
    }

    #[test]
    fn the_printer_menu_shields_the_rows_that_ask() {
        let mut q = Queue::new("Laser");
        q.user = "ann".into();
        q.refresh(&snap());
        let shielded = |q: &Queue| -> Vec<String> {
            (q.bar.menus[PRINTER_MENU].items().iter())
                .filter_map(|row| match row {
                    MenuItem::Entry {
                        label,
                        shield: true,
                        ..
                    } => Some(label.clone()),
                    _ => None,
                })
                .collect()
        };
        assert!(shielded(&q).is_empty(), "no shield until asked");
        let helper = cups::Prompts {
            any: true,
            set_default: true,
            cancel_all: false,
        };
        q.shield(helper, &snap());
        assert_eq!(
            shielded(&q),
            ["Set as Default Printer", "Pause Printing"],
            "cancelling asks only for other people's documents"
        );
        let mut s = snap();
        s.jobs[1].owner = "bob".into();
        q.refresh(&s);
        assert_eq!(
            shielded(&q),
            [
                "Set as Default Printer",
                "Pause Printing",
                "Cancel All Documents"
            ],
            "one of the documents is bob's"
        );
        let pkexec = cups::Prompts {
            set_default: false,
            cancel_all: true,
            ..helper
        };
        q.shield(pkexec, &snap());
        assert_eq!(
            shielded(&q),
            ["Pause Printing", "Cancel All Documents"],
            "the account sets its own default"
        );
    }

    #[test]
    fn the_document_menus_shield_another_accounts_document() {
        use reprisekit::access::accesskit::Role;
        let ctx = ctx();
        let mut s = snap();
        s.jobs[1].owner = "bob".into();
        let mut q = Queue::new("Laser");
        q.user = "ann".into();
        q.refresh(&s);
        let popup = |q: &mut Queue| -> Vec<bool> {
            let mut tree = Tree::window("queue", CLIENT);
            q.popup.as_ref().expect("a menu").access(&mut tree, ROOT);
            assert_eq!(q.key(&key(keysym::ESCAPE), &s, &ctx), Outcome::Redraw);
            (tree.nodes())
                .filter(|(_, n)| n.role() == Role::MenuItem)
                .map(|(_, n)| n.description() == Some("Needs an administrator's password"))
                .collect()
        };
        let menus = |q: &mut Queue, i: usize| {
            let (x, y) = row_point(q, &ctx, i);
            q.press(one(x, y), BTN_RIGHT, &s, &ctx);
            let pointer = popup(q);
            q.key(&key(keysym::MENU), &s, &ctx);
            let keyboard = popup(q);
            let bar = (q.bar.menus[DOCUMENT_MENU].items().iter())
                .map(|r| matches!(r, MenuItem::Entry { shield: true, .. }))
                .collect();
            [bar, pointer, keyboard]
        };
        assert_eq!(menus(&mut q, 1), [[false; 4]; 3], "no shield until asked");
        let asks = cups::Prompts {
            any: true,
            ..Default::default()
        };
        q.shield(asks, &s);
        assert_eq!(menus(&mut q, 1), [[true; 4]; 3], "bob's");
        assert_eq!(menus(&mut q, 0), [[false; 4]; 3], "the account's own");
    }

    #[test]
    fn the_document_rows_follow_the_jobs_state() {
        let on = |rows: &[(MenuItem, Option<Outcome>)]| -> Vec<bool> {
            rows.iter().map(|(_, a)| a.is_some()).collect()
        };
        assert_eq!(
            on(&document_rows(Some(&job(1, JobState::Printing)), false)),
            [true, false, false, true]
        );
        assert_eq!(
            on(&document_rows(Some(&job(2, JobState::Held)), false)),
            [false, true, false, true]
        );
        assert_eq!(
            on(&document_rows(Some(&job(4, JobState::Stopped)), false)),
            [false, false, true, true]
        );
        let kept = Job {
            preserved: true,
            ..job(5, JobState::Aborted)
        };
        assert_eq!(
            on(&document_rows(Some(&kept), false)),
            [false, false, true, true]
        );
        assert_eq!(
            on(&document_rows(Some(&job(5, JobState::Aborted)), false)),
            [false, false, false, true],
            "an aborted job without its files cannot restart"
        );
        assert_eq!(
            on(&document_rows(None, false)),
            [false, false, false, false]
        );
    }

    #[test]
    fn an_aborted_document_is_listed_restarts_and_cancels_by_purging() {
        let ctx = ctx();
        let mut s = snap();
        s.aborted = vec![Job {
            preserved: true,
            ..job(3, JobState::Aborted)
        }];
        let mut q = Queue::new("Laser");
        q.refresh(&s);
        assert_eq!(q.ids, [1, 2, 3, 4]);
        assert_eq!(q.list.view.rows[2].cells[1], "Error");
        assert_eq!(q.list.view.rows[3].cells[1], "Stopped");
        assert_eq!(q.status, "4 documents in queue");
        let (x, y) = row_point(&q, &ctx, 2);
        q.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(
            q.chosen(DOCUMENT_MENU, 2, &s),
            Outcome::Job(3, JobOp::Restart)
        );
        assert_eq!(
            q.key(&key(keysym::DELETE), &s, &ctx),
            Outcome::Job(3, JobOp::Remove)
        );
    }

    #[test]
    fn delete_with_ctrl_or_alt_held_cancels_no_document() {
        let ctx = ctx();
        let s = snap();
        let mut q = Queue::new("Laser");
        q.refresh(&s);
        let (x, y) = row_point(&q, &ctx, 1);
        q.press(one(x, y), BTN_LEFT, &s, &ctx);
        for (ctrl, alt) in [(true, true), (true, false), (false, true)] {
            for shift in [false, true] {
                let mut k = key(keysym::DELETE);
                k.mods = repriseapp::Mods { ctrl, shift, alt };
                assert_eq!(q.key(&k, &s, &ctx), Outcome::None, "{:?}", k.mods);
            }
        }
        assert_eq!(
            q.key(&key(keysym::DELETE), &s, &ctx),
            Outcome::Job(2, JobOp::Cancel)
        );
    }

    #[test]
    fn a_rows_menu_and_delete_act_on_its_document() {
        let ctx = ctx();
        let s = snap();
        let mut q = Queue::new("Laser");
        q.refresh(&s);
        let (x, y) = row_point(&q, &ctx, 1);
        assert_eq!(q.press(one(x, y), BTN_RIGHT, &s, &ctx), Outcome::Redraw);
        q.key(&key(keysym::DOWN), &s, &ctx);
        assert_eq!(
            q.key(&key(keysym::RETURN), &s, &ctx),
            Outcome::Job(2, JobOp::Resume)
        );
        assert_eq!(
            q.key(&key(keysym::DELETE), &s, &ctx),
            Outcome::Job(2, JobOp::Cancel)
        );
        assert_eq!(q.key(&key(keysym::ESCAPE), &s, &ctx), Outcome::Close);
    }

    #[test]
    fn shift_f10_opens_the_documents_menu_and_f10_alone_the_menu_bar() {
        let ctx = ctx();
        let s = snap();
        let mut q = Queue::new("Laser");
        q.refresh(&s);
        let (x, y) = row_point(&q, &ctx, 1);
        q.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(q.key(&key(keysym::F10), &s, &ctx), Outcome::Redraw);
        assert!(q.popup.is_none(), "F10 alone goes to the menu bar");
        assert!(q.bar.is_active());
        let mut shift_f10 = key(keysym::F10);
        shift_f10.mods.shift = true;
        assert_eq!(q.key(&shift_f10, &s, &ctx), Outcome::Redraw);
        assert!(!q.bar.is_active(), "the menu bar lets go");
        assert_eq!(
            q.key(&key(keysym::RETURN), &s, &ctx),
            Outcome::Job(2, JobOp::Resume),
            "the held document's first live row is picked"
        );
    }

    #[test]
    fn a_menu_open_when_the_prompts_arrive_wears_the_shield_when_it_opens_again() {
        let ctx = ctx();
        let s = snap();
        let mut q = Queue::new("Laser");
        q.refresh(&s);
        let pause_shielded = |q: &Queue| {
            matches!(
                q.bar.menus[PRINTER_MENU].items()[1],
                MenuItem::Entry { shield: true, .. }
            )
        };
        q.key(&key(keysym::F10), &s, &ctx);
        q.key(&key(keysym::RETURN), &s, &ctx);
        assert_eq!(q.bar.open, Some(PRINTER_MENU));
        let any = cups::Prompts {
            any: true,
            ..Default::default()
        };
        q.shield(any, &s);
        q.freshen(&s);
        assert_eq!(q.bar.open, Some(PRINTER_MENU), "the open menu stays");
        q.blur();
        q.freshen(&s);
        assert!(pause_shielded(&q));
    }

    #[test]
    fn the_printer_menu_pauses_and_resumes() {
        let ctx = ctx();
        let mut s = snap();
        let mut q = Queue::new("Laser");
        q.refresh(&s);
        assert_eq!(q.chosen(PRINTER_MENU, 1, &s), Outcome::Pause);
        s.printers[0].state = PrinterState::Stopped;
        q.refresh(&s);
        assert_eq!(q.chosen(PRINTER_MENU, 1, &s), Outcome::Resume);
        assert_eq!(q.chosen(PRINTER_MENU, 7, &s), Outcome::Close);
        assert_eq!(q.key(&key(keysym::F10), &s, &ctx), Outcome::Redraw);
        q.key(&key(keysym::RETURN), &s, &ctx);
        assert_eq!(q.bar.open, Some(PRINTER_MENU));
        q.key(&key(keysym::RIGHT), &s, &ctx);
        assert_eq!(q.bar.open, Some(DOCUMENT_MENU));
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_queue() {
        let ctx = ctx();
        let mut q = Queue::new("Laser");
        q.refresh(&snap());
        q.list.view.selection.set_only(Some(0));
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        q.draw(&mut c, &ctx);
        reprisekit::raster::write_preview(&c, "printers-queue.png");
    }
}
