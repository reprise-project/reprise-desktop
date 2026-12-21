//! The administrator shield on a message box's buttons, a page's task links (enabled and greyed),
//! a task pane's rows, a command bar's commands and a menu's rows, in Classic, every Blue scheme
//! and Glass light and dark, written to `target/reprisekit-gallery-shield@<scale>.png`.

use crate::interfaces;
use reprisekit::controls::commandbar::{self, Commandbar, Drop};
use reprisekit::controls::form::{self, Form, Item};
use reprisekit::controls::menu::{MenuItem, MenuLayout, MenuStyle, draw_menu};
use reprisekit::controls::msgbox;
use reprisekit::controls::taskpane::{self, Row, Section, TaskPane};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{Align, TextRenderer};
use reprisekit::theme::{Color, FontConfig};

const LABEL_W: i32 = 110;
const LINKS: (i32, i32) = (170, 60);
const PANE: (i32, i32) = (200, 130);
const BAR_W: i32 = 440;
const GAP: i32 = 10;

fn delete_account() -> msgbox::Fields {
    msgbox::Fields {
        text: "Delete the account Ada?".into(),
        icon: None,
        buttons: vec![
            "&Delete Files".into(),
            "&Keep Files".into(),
            "Cancel".into(),
        ],
        default: 2,
        min_text_h: None,
        min_w: 0,
        max_w: 0,
        shield: [true, true, false],
    }
}

pub fn render(s: i32) -> Canvas {
    let looks = interfaces::every_look();
    let head = TextRenderer::load(&FontConfig::default());
    let box_w = (looks.iter())
        .map(|(_, t)| {
            let text = TextRenderer::load(&t.fonts);
            msgbox::client(&delete_account(), &text, t.fonts.size_px, t.text).0 + GAP
        })
        .max()
        .unwrap_or(0);
    let row_h = 160;
    let w = LABEL_W + box_w + LINKS.0 + PANE.0 + BAR_W + 4 * GAP;
    let mut c = Canvas::new((w * s) as u32, (looks.len() as i32 * row_h * s) as u32);
    c.fill_rect(c.bounds(), Color::rgb(0x40, 0x40, 0x40));
    for (i, (name, base)) in looks.iter().enumerate() {
        let y = i as i32 * row_h;
        head.draw(
            &mut c,
            Rect::new(4, y + 4, LABEL_W - 8, 16).scaled(s),
            name,
            true,
            Color::rgb(0xFF, 0xFF, 0xFF),
            Align::Left,
            11 * s as u32,
        );
        let theme = base.scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        let (p, px) = (theme.paint(), theme.fonts.size_px);

        let f = delete_account();
        let (bw, bh) = msgbox::client(&f, &text, px, theme.text);
        let mut b = Canvas::new((bw * s) as u32, (bh * s) as u32);
        b.fill_rect(b.bounds(), theme.colors.button_face);
        let built = msgbox::form(&f, &text, px, theme.text);
        form::draw(&mut b, &text, &p, &built, false, px);
        c.blit_canvas(LABEL_W * s, (y + 4) * s, &b);

        let mut links = Form::new(vec![
            Item::task_at("add", 6, 8, LINKS.0 - 12, "Add an account").shielded(),
            Item::task_at("remove", 6, 30, LINKS.0 - 12, "Remove the account").shielded(),
        ]);
        links.set_enabled("remove", false);
        let mut l = Canvas::new((LINKS.0 * s) as u32, (LINKS.1 * s) as u32);
        let ground = reprisekit::look::widgets::page::inks(&p)
            .map_or(theme.colors.button_face, |inks| inks.pane[0]);
        l.fill_rect(l.bounds(), ground);
        form::draw(&mut l, &text, &p, &links, false, px);
        let x = LABEL_W + box_w + GAP;
        c.blit_canvas(x * s, (y + 4) * s, &l);

        let row = |label: &str, enabled: bool| Row {
            enabled,
            ..Row::new(label, None).shielded()
        };
        let tp = TaskPane {
            sections: vec![Section::links(
                "Tasks",
                vec![
                    row("Add a printer", true),
                    row("Pause printing", false),
                    Row::new("See what's printing", None),
                ],
            )],
            ..Default::default()
        };
        let r = Rect::new(0, 0, PANE.0, PANE.1);
        let lay = taskpane::layout(&tp, &text, base.fonts.size_px, r, &base.controls());
        let mut t = Canvas::new((PANE.0 * s) as u32, (PANE.1 * s) as u32);
        taskpane::draw(&mut t, &text, &p, &tp, &lay, px);
        let x = x + LINKS.0 + GAP;
        c.blit_canvas(x * s, (y + 4) * s, &t);

        let bar = Commandbar {
            left: vec![
                commandbar::Item::new("Organize", 0).drop(Drop::Menu),
                commandbar::Item::new("Add a printer", 1).shield(true),
                commandbar::Item::new("Pause printing", 2)
                    .shield(true)
                    .enabled(false),
            ],
            ..Default::default()
        };
        let cm = base.controls();
        let one = TextRenderer::load(&base.fonts);
        let br = Rect::new(0, 0, BAR_W, commandbar::height(&cm));
        let bl = commandbar::layout(&bar, br, &one, base.fonts.size_px, &cm);
        let mut b = Canvas::new((br.width * s) as u32, (br.height * s) as u32);
        commandbar::draw(&mut b, &text, &p, &bar, &bl, px);
        let x = x + PANE.0 + GAP;
        c.blit_canvas(x * s, (y + 4) * s, &b);

        let rows = vec![
            MenuItem::item("&Open").bold(true),
            MenuItem::Separator,
            MenuItem::item("Set as De&fault Printer").shield(true),
            MenuItem::item("Pa&use Printing")
                .shield(true)
                .enabled(false),
            MenuItem::item("P&roperties"),
        ];
        let style = MenuStyle::context_for(base, &rows).fit(&one, &rows, base.fonts.size_px, 300);
        let ml = MenuLayout::compute_styled(&style, &rows, usize::MAX).scaled(s);
        let mut m = Canvas::new(ml.width as u32, ml.height as u32);
        draw_menu(&mut m, &theme, &text, &ml, &rows, Some(2), "", false);
        c.blit_canvas(x * s, (y + 12 + br.height) * s, &m);
    }
    c
}
