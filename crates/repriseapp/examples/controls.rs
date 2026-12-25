//! `cargo run -p repriseapp --example controls`

use repriseapp::keys::form_input;
use repriseapp::{App, Ctx, Event, Reply, WinId};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::statusbar::{self, Panel, StatusBar};
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::trackbar::{self, TrackBar};

const W: i32 = 420;
const H: i32 = 300;

struct Controls {
    form: Form,
    bar: StatusBar,
}

fn build_form() -> Form {
    let mut greyed = TrackBar::new(13, 18);
    greyed.enabled = false;
    Form::new(vec![
        Item::label("lbl", Rect::new(12, 14, 70, 13), "Fi&nd what:"),
        Item::edit("find", Rect::new(90, 11, 200, 20), "", true),
        Item::group("grp", Rect::new(12, 48, 180, 74), "Direction"),
        Item::radio("up", 24, 68, "&Up", "dir"),
        Item::radio("down", 24, 90, "&Down", "dir").checked(true),
        Item::radio("off", 212, 68, "Disa&bled", "other").enabled(false),
        Item::check("chk", 212, 90, "Disabled check").checked(true).enabled(false),
        Item::new("track", Rect::new(24, 140, 71, trackbar::HEIGHT), Control::TrackBar(greyed)),
        Item::edit("greyed", Rect::new(212, 116, 150, 20), "Greyed text", false),
        Item::combo("list", 212, 146, 150, &["(None)", "Blank"], 4),
        Item::check("box", 24, 196, "&Check box"),
        Item::button("ok", Rect::new(236, 236, 75, 23), "OK", true, true),
        Item::button("cancel", Rect::new(321, 236, 75, 23), "Cancel", true, false),
    ])
}

fn build_bar() -> StatusBar {
    StatusBar {
        panels: vec![
            Panel { text: String::new(), width: 0, pad: statusbar::TEXT_PAD, icon: None },
            Panel { text: "Ln 1, Col 1".into(), width: 356, pad: statusbar::TEXT_PAD, icon: None },
        ],
        grip: true,
        slider: None,
    }
}

fn reply_for(out: form::Event) -> Reply {
    if out == form::Event::None { Reply::none() } else { Reply::redraw() }
}

impl App for Controls {
    fn title(&self) -> String {
        "Controls".into()
    }
    fn app_id(&self) -> String {
        "reprise.controls".into()
    }
    fn initial_size(&self) -> (i32, i32) {
        (W, H)
    }

    fn event(&mut self, _win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        match ev {
            Event::CloseRequest => Reply { quit: true, ..Default::default() },
            Event::Blink => {
                self.form.blink(ctx.caret_on);
                Reply::redraw()
            }
            ev => form_input(&mut self.form, &ev, ctx).map_or_else(Reply::none, reply_for),
        }
    }

    fn draw(&mut self, _win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let cs = &ctx.theme.colors;
        let px = ctx.theme.fonts.size_px;
        c.fill_rect(Rect::new(0, 0, ctx.size.0, ctx.size.1), cs.button_face);
        form::draw(c, &ctx.text, &Paint { s: 1, ..ctx.theme.paint() }, &self.form, true, px);
        let r = Rect::new(0, ctx.size.1 - statusbar::HEIGHT, ctx.size.0, statusbar::HEIGHT);
        statusbar::draw(c, &ctx.text, &Paint { s: 1, ..ctx.theme.paint() }, &self.bar, r, px);
    }
}

impl repriseapp::Extended for Controls {}

fn main() {
    env_logger::init();
    repriseapp::run(Box::new(Controls { form: build_form(), bar: build_bar() }))
        .unwrap_or_else(|e| e.exit());
}
