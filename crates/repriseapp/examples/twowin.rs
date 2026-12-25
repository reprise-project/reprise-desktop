//! A main window and a fixed dialog, for checking the compositor's dialog frame. `--modal` makes
//! the dialog gate the main window's input.
//!
//! `cargo run -p repriseapp --example twowin`

use repriseapp::keys::form_input;
use repriseapp::{App, Child, Ctx, Event, MAIN, Reply, WinId};
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, Form, Item};
use reprisekit::raster::{Canvas, Rect};

const DIALOG: WinId = WinId::named("dialog");

struct TwoWin {
    main: Form,
    dialog: Form,
    open: bool,
    modal: bool,
}

impl TwoWin {
    fn new(modal: bool) -> TwoWin {
        let at = |x, y| Rect::new(x, y, BUTTON_W, BUTTON_H);
        let y = 150 - 10 - BUTTON_H;
        TwoWin {
            main: Form::new(vec![Item::button("open", at(20, 20), "&Dialog...", true, false)]),
            dialog: Form::new(vec![
                Item::button("ok", at(300 - 16 - 2 * BUTTON_W, y), "OK", true, true),
                Item::button("cancel", at(300 - 10 - BUTTON_W, y), "Cancel", true, false),
            ]),
            open: false,
            modal,
        }
    }
}

impl App for TwoWin {
    fn title(&self) -> String {
        "Two Windows".into()
    }
    fn app_id(&self) -> String {
        "reprise.twowin".into()
    }
    fn initial_size(&self) -> (i32, i32) {
        (480, 320)
    }

    fn children(&self) -> Vec<Child> {
        if !self.open {
            return Vec::new();
        }
        vec![Child {
            id: DIALOG,
            title: "Dialog".into(),
            size: (300, 150),
            fixed: true,
            modal: self.modal,
        }]
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let main = win == MAIN;
        if ev == Event::CloseRequest && main {
            return Reply { quit: true, ..Default::default() };
        }
        let form = if main { &mut self.main } else { &mut self.dialog };
        match form_input(form, &ev, ctx) {
            Some(form::Event::Cancel) if main => return Reply::none(),
            Some(form::Event::Pressed(_) | form::Event::Default | form::Event::Cancel) => {
                self.open = main;
            }
            None if ev == Event::CloseRequest => self.open = false,
            Some(form::Event::None) | None => return Reply::none(),
            Some(_) => {}
        }
        Reply::redraw_all()
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
        let form = if win == MAIN { &self.main } else { &self.dialog };
        let px = ctx.theme.fonts.size_px;
        form::draw(c, &ctx.text, &ctx.theme.paint(), form, true, px);
    }
}

impl repriseapp::Extended for TwoWin {}

fn main() {
    env_logger::init();
    let modal = std::env::args().any(|a| a == "--modal");
    repriseapp::run(Box::new(TwoWin::new(modal))).unwrap_or_else(|e| e.exit());
}
