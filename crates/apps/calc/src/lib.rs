//! Calculator: the window around `reprisekit::controls::calculator`, with its menu bar and
//! the clipboard. The view picked and the History pane are kept between runs in
//! `$XDG_STATE_HOME/reprise/calc.toml`.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("calc");

use repriseapp::about::{AboutBox, HELP_ABOUT, help_menu};
use repriseapp::keys::{AltArm, form_input};
use repriseapp::{
    App, BTN_MIDDLE, Child, Ctx, Event, Extended, KeyInput, MAIN, PointerInput, Reply, WinId,
};
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::calculator::{self, Calc, Mode, Press};
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::menubar::{self, Action, Bar, Key};
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::{EditKey, keysym};
use reprisekit::theme::Theme;
use reprisekit::tr;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

mod title {
    pub const EDIT: usize = 0;
    pub const VIEW: usize = 1;
    pub const HELP: usize = 2;
}

mod row {
    pub const COPY: usize = 0;
    pub const PASTE: usize = 1;
    pub const STANDARD: usize = 0;
    pub const SCIENTIFIC: usize = 1;
    pub const HISTORY: usize = 3;
    pub const ABOUT: usize = super::HELP_ABOUT;
}

fn menus() -> Vec<(String, Vec<MenuItem>)> {
    let mi = |label: String, shortcut: Option<&str>| {
        MenuItem::item(&label).shortcut(shortcut.map(str::to_string))
    };
    vec![
        (
            tr!("menu-edit"),
            vec![
                mi(tr!("menu-copy"), Some("Ctrl+C")),
                mi(tr!("menu-paste"), Some("Ctrl+V")),
            ],
        ),
        (
            tr!("menu-view"),
            vec![
                mi(tr!("menu-standard"), None).radio(true),
                mi(tr!("menu-scientific"), None).radio(true),
                MenuItem::Separator,
                mi(tr!("menu-history"), Some("Ctrl+H")),
            ],
        ),
        help_menu(&tr!("menu-about")),
    ]
}

/// What Calculator keeps between runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    scientific: bool,
    history: bool,
}

struct Calculator {
    calc: Calc,
    history: bool,
    /// The state file and what it holds, once [`Calculator::restore`] read it.
    kept: Option<(PathBuf, Kept)>,
    form: Form,
    bar: Bar,
    alt_arm: AltArm,
    about: AboutBox,
    app_icon: Option<Canvas>,
    /// The forms theme of the last event, which the About box's window is sized for.
    forms: Theme,
    /// The client size last asked for.
    asked: (i32, i32),
}

impl Calculator {
    fn new() -> Calculator {
        let calc = Calc::new(Mode::Standard);
        let mut c = Calculator {
            form: calculator::form(&calc, false),
            calc,
            history: false,
            kept: None,
            bar: Bar::new(menus()),
            alt_arm: AltArm::default(),
            about: AboutBox::default(),
            app_icon: None,
            forms: Theme::default(),
            asked: (0, 0),
        };
        c.sync_menus();
        c
    }

    /// Takes the view and the History pane kept at `path`.
    fn restore(&mut self, path: PathBuf) {
        let k: Kept = repriseconf::statefile::load(&path);
        let mode = if k.scientific {
            Mode::Scientific
        } else {
            Mode::Standard
        };
        self.calc.set_mode(mode);
        self.history = k.history;
        self.relayout();
        self.kept = Some((path, k));
    }

    /// Writes the view and the History pane when they changed since they were last kept: only
    /// the one that changed, so another Calculator's change to the other stands.
    fn persist(&mut self) {
        let now = Kept {
            scientific: self.calc.mode == Mode::Scientific,
            history: self.history,
        };
        if let Some((path, saved)) = &mut self.kept
            && *saved != now
            && repriseconf::statefile::save_changes(path, saved, &now)
        {
            *saved = now;
        }
    }

    fn sync_menus(&mut self) {
        let set = |item: &mut MenuItem, on: bool| item.set_checked(on);
        let view = &mut self.bar.menus[title::VIEW];
        set(&mut view[row::STANDARD], self.calc.mode == Mode::Standard);
        set(
            &mut view[row::SCIENTIFIC],
            self.calc.mode == Mode::Scientific,
        );
        set(&mut view[row::HISTORY], self.history);
    }

    /// The client size for the mode and history at `ctx`'s text size, under the menu bar.
    fn size(&self, ctx: &Ctx) -> (i32, i32) {
        let (w, h) = ctx
            .forms()
            .text
            .size(calculator::client(self.calc.mode, self.history));
        (w, h + menubar::bar_h(&ctx.theme.controls()))
    }

    /// The pad's theme and origin: the forms at the largest text size that fits the window under
    /// the menu bar (the compositor may hold it smaller than [`Calculator::size`]), the pad
    /// centred across it.
    fn pad(&self, ctx: &Ctx) -> (Theme, (i32, i32)) {
        let bar = menubar::bar_h(&ctx.theme.controls());
        let client = calculator::client(self.calc.mode, self.history);
        let room = (ctx.size.0, ctx.size.1 - bar);
        let forms = ctx.forms_within(client, room);
        let w = forms.text.size(client).0;
        (forms, ((room.0 - w).max(0) / 2, bar))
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

    /// Rebuilds the pad for a new mode or history panel.
    fn relayout(&mut self) {
        let origin = self.form.origin;
        self.form = calculator::form(&self.calc, self.history);
        self.form.origin = origin;
        self.sync_menus();
    }

    fn input(&mut self, input: calculator::Input) -> Reply {
        if self.calc.input(input) {
            calculator::follow(&mut self.form, &self.calc);
            Reply::redraw()
        } else {
            Reply::none()
        }
    }

    fn command(&mut self, title: usize, row: usize) -> Reply {
        match (title, row) {
            (title::EDIT, row::COPY) => Reply {
                copy: self.calc.copy_text(),
                ..Reply::none()
            },
            (title::EDIT, row::PASTE) => Reply {
                paste: true,
                ..Reply::redraw()
            },
            (title::VIEW, row::STANDARD) => self.set_mode(Mode::Standard),
            (title::VIEW, row::SCIENTIFIC) => self.set_mode(Mode::Scientific),
            (title::VIEW, row::HISTORY) => {
                self.history = !self.history;
                self.relayout();
                self.persist();
                Reply::redraw()
            }
            (title::HELP, row::ABOUT) => {
                (self.about).open(tr!("title-about"), &tr!("name"), self.app_icon.clone());
                Reply::redraw()
            }
            _ => Reply::redraw(),
        }
    }

    fn set_mode(&mut self, mode: Mode) -> Reply {
        self.calc.set_mode(mode);
        self.relayout();
        self.persist();
        Reply::redraw()
    }

    fn press(&mut self, id: &str) -> Reply {
        match calculator::press_of(id) {
            Some(Press::Input(i)) => self.input(i),
            Some(Press::Angle(a)) => {
                self.calc.angle = a;
                calculator::follow(&mut self.form, &self.calc);
                Reply::redraw()
            }
            Some(Press::ClearHistory) => {
                self.calc.clear_history();
                calculator::follow(&mut self.form, &self.calc);
                Reply::redraw()
            }
            None => Reply::redraw(),
        }
    }

    fn form_event(&mut self, ev: form::Event) -> Reply {
        match ev {
            form::Event::Pressed(id) => self.press(id),
            form::Event::Changed(calculator::HISTORY_LIST) => {
                if let Some(i) = calculator::picked_line(&self.form, &self.calc) {
                    self.calc.reuse(i);
                }
                Reply::redraw()
            }
            form::Event::Changed(id) => self.press(id),
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    fn key(&mut self, k: &KeyInput, ev: &Event, ctx: &Ctx) -> Reply {
        if k.sym == keysym::ALT_L || k.sym == keysym::ALT_R {
            self.alt_arm.press_alt(k.mods);
            return Reply::none();
        }
        self.alt_arm.interrupt();
        let lay = self.bar_layout(ctx);
        let px = ctx.theme.fonts.size_px;
        let access = k.utf8.as_deref().and_then(|s| s.chars().next());
        let bar_key = Key::from_input(k.sym, k.utf8.as_deref(), k.mods.shift, k.mods.alt);
        if let Some(bk) = bar_key {
            match self.bar.key(bk, &lay, &ctx.text, &ctx.theme, px) {
                Action::Chosen { title, row, .. } => return self.command(title, row),
                Action::Redraw => return Reply::redraw(),
                Action::Ignored | Action::Passed => {}
            }
        }
        match &k.edit {
            Some(EditKey::Copy) => return self.command(title::EDIT, row::COPY),
            Some(EditKey::Paste) => return self.command(title::EDIT, row::PASTE),
            _ => {}
        }
        if k.mods.ctrl && matches!(k.sym, 0x68 | 0x48) {
            return self.command(title::VIEW, row::HISTORY);
        }
        if !k.mods.alt
            && let Some(input) = calculator::input_for(k.sym, access, k.mods.ctrl)
        {
            return self.input(input);
        }
        match form_input(&mut self.form, ev, ctx) {
            Some(e) => self.form_event(e),
            None => Reply::none(),
        }
    }

    fn key_up(&mut self, k: &KeyInput, ctx: &Ctx) -> Reply {
        if k.sym != keysym::ALT_L && k.sym != keysym::ALT_R {
            self.alt_arm.interrupt();
            return Reply::none();
        }
        if !self.alt_arm.release_alt() {
            return Reply::none();
        }
        let lay = self.bar_layout(ctx);
        let px = ctx.theme.fonts.size_px;
        self.bar.key(Key::Activate, &lay, &ctx.text, &ctx.theme, px);
        Reply::redraw()
    }

    fn pointer(&mut self, p: &PointerInput, ev: &Event, ctx: &Ctx) -> Reply {
        if matches!(p, PointerInput::Press { .. }) {
            self.alt_arm.interrupt();
        }
        let lay = self.bar_layout(ctx);
        let px = ctx.theme.fonts.size_px;
        let mut title_lit = false;
        match *p {
            PointerInput::Press { x, y, .. } => {
                match self.bar.press(x, y, &lay, &ctx.text, &ctx.theme, px) {
                    Action::Chosen { title, row, .. } => return self.command(title, row),
                    Action::Redraw => return Reply::redraw(),
                    Action::Passed => {
                        return Reply {
                            redraw: true,
                            ..self.pointer(p, ev, ctx)
                        };
                    }
                    Action::Ignored => {}
                }
            }
            PointerInput::Motion { x, y } if self.bar.open.is_some() => {
                self.bar.motion(x, y, &lay, &ctx.text, &ctx.theme, px);
                return Reply::redraw();
            }
            PointerInput::Motion { x, y } => title_lit = self.bar.hover(x, y, &lay),
            PointerInput::Leave => title_lit = self.bar.leave(),
            _ => {}
        }
        if let PointerInput::Press {
            x,
            y,
            button: BTN_MIDDLE,
            ..
        } = *p
            && self
                .form
                .rect(calculator::DISPLAY)
                .is_some_and(|r| r.contains(x, y))
        {
            return Reply {
                paste_primary: true,
                ..Reply::none()
            };
        }
        let mut reply = match form_input(&mut self.form, ev, ctx) {
            Some(e) => self.form_event(e),
            None => Reply::none(),
        };
        reply.redraw |= title_lit && ctx.styled();
        reply
    }
}

impl App for Calculator {
    fn title(&self) -> String {
        tr!("name")
    }

    fn app_id(&self) -> String {
        "reprise.calc".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        self.asked
    }

    fn children(&self) -> Vec<Child> {
        self.about.child(&self.forms).into_iter().collect()
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.forms = ctx.forms();
        if self.app_icon.is_none() {
            self.app_icon = ctx.icons.get("accessories-calculator", 32);
        }
        if self.about.owns(win) {
            return self.about.event(&ev, &ctx.text, &self.forms);
        }
        self.form.origin = self.pad(ctx).1;
        let mut reply = match &ev {
            Event::Key(k) => self.key(k, &ev, ctx),
            Event::KeyUp(k) => self.key_up(k, ctx),
            Event::Pointer(p) => self.pointer(p, &ev, ctx),
            Event::Pasted(text) | Event::PastedPrimary(text) => {
                if self.calc.paste(text) {
                    calculator::follow(&mut self.form, &self.calc);
                } else if !text.trim().is_empty() {
                    repriseapp::sound::event(repriseapp::sound::Event::Warning);
                }
                Reply::redraw()
            }
            Event::CloseRequest => Reply {
                quit: true,
                ..Reply::none()
            },
            Event::Focus(false) => {
                self.alt_arm.interrupt();
                self.bar.close();
                Reply::redraw()
            }
            Event::Resized | Event::Focus(_) => Reply::redraw(),
            _ => match form_input(&mut self.form, &ev, ctx) {
                Some(e) => self.form_event(e),
                None => Reply::none(),
            },
        };
        let size = self.size(ctx);
        reply.ask_size(&mut self.asked, size);
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        if self.about.owns(win) {
            return self.about.draw(c, &ctx.forms(), &ctx.text);
        }
        let (forms, origin) = self.pad(ctx);
        self.form.origin = origin;
        c.fill_rect(c.bounds(), forms.colors.button_face);
        let p = Paint {
            s: 1,
            ..forms.paint()
        };
        calculator::draw(
            c,
            &ctx.text,
            &p,
            &self.form,
            &self.calc,
            forms.fonts.size_px,
        );
        let lay = self.bar_layout(ctx);
        self.bar.draw(c, &ctx.text, &ctx.theme, &lay);
    }
}

impl Extended for Calculator {
    fn fixed(&self) -> bool {
        true
    }

    fn popup(&mut self, win: WinId, _ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        (win == MAIN && self.bar.open.is_some()).then(|| Box::new(&mut self.bar) as Box<dyn Hosted>)
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        if self.about.owns(win) {
            return self.about.access(tree, &ctx.text, &ctx.forms());
        }
        let menus = self.bar.access(&self.bar_layout(ctx), tree, ROOT);
        let px = self.pad(ctx).0.fonts.size_px;
        let focus = calculator::access(&self.form, &self.calc, tree, ROOT, &ctx.text, px);
        if let Some(f) = menus.or(focus) {
            tree.set_focus(f);
        }
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(_args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let mut calc = Calculator::new();
    calc.restore(repriseconf::statefile::path("calc"));
    let forms = repriseapp::start_forms();
    calc.asked = {
        let (w, h) = forms
            .text
            .size(calculator::client(calc.calc.mode, calc.history));
        (w, h + menubar::bar_h(&forms.controls()))
    };
    repriseapp::run(Box::new(calc)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests;
