//! The ribbon in Classic and Glass light and dark: at rest, a command lit, the View tab, key tips
//! at the top and on a tab, narrow with groups folded and one open in its drawer, minimized and
//! minimized with a tab's drawer open, written to `target/reprisekit-gallery-ribbon@<scale>.png`.

use crate::interfaces;
use reprisekit::art::cmdglyph::{self, CmdGlyph};
use reprisekit::controls::menu::{MenuCtx, MenuItem};
use reprisekit::controls::ribbon::{
    self, Command, Group, Icon, Key, Kind, Layout, Ribbon, Size, Tab, Target,
};
use reprisekit::interface::Interface;
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{Align, TextRenderer};
use reprisekit::theme::{Color, FontConfig, Theme};

const WIDE: i32 = 620;
const NARROW: i32 = 300;
const LABEL_W: i32 = 110;
/// Room under a ribbon for a drawer.
const BELOW: i32 = 100;

fn glyph(g: CmdGlyph, px: i32, s: i32) -> Icon {
    Icon::Picture(cmdglyph::canvas(g, px * s, 1))
}

fn mark(side: i32, s: i32) -> Icon {
    let mut c = Canvas::with_scale(side as u32, side as u32, s);
    c.fill_rect(
        Rect::new(2, 2, side - 4, side - 4),
        Color::rgb(0xFF, 0xFF, 0xFF),
    );
    c.fill_rect(Rect::new(4, 4, side - 8, side - 8), Color::rgb(0, 0, 0));
    Icon::Mask(c)
}

fn sample(s: i32) -> Ribbon {
    let b = |id: u32, label: &str, kind: Kind| Command::new(id, label, kind);
    let tool = |id, label: &str, on, tip: &str| {
        b(id, label, Kind::Toggle(on))
            .size(Size::Bare)
            .icon(mark(16, s))
            .tip(tip)
    };
    let palette = [
        (0x00, 0x00, 0x00),
        (0x80, 0x80, 0x80),
        (0x80, 0x00, 0x00),
        (0xFF, 0x00, 0x00),
        (0xFF, 0x80, 0x00),
        (0xFF, 0xFF, 0x00),
        (0x00, 0x80, 0x00),
        (0x00, 0xFF, 0xFF),
        (0x00, 0x00, 0xFF),
        (0x80, 0x00, 0x80),
        (0xFF, 0xFF, 0xFF),
        (0xC0, 0xC0, 0xC0),
    ]
    .map(|(r, g, b)| (Color::rgb(r, g, b), String::new()))
    .to_vec();
    let group = |label: &str, tip: &str, icon: Icon, commands| Group {
        label: label.into(),
        icon,
        tip: tip.into(),
        commands,
    };
    let home = Tab {
        label: "Home".into(),
        tip: "H".into(),
        groups: vec![
            group(
                "Clipboard",
                "ZC",
                glyph(CmdGlyph::Paste, 32, s),
                vec![
                    b(1, "Paste", Kind::Split(vec![MenuItem::item("Paste from")]))
                        .size(Size::Large)
                        .icon(glyph(CmdGlyph::Paste, 32, s))
                        .tip("V"),
                    b(2, "Cut", Kind::Button)
                        .icon(glyph(CmdGlyph::Cut, 16, s))
                        .tip("X"),
                    b(3, "Copy", Kind::Button)
                        .icon(glyph(CmdGlyph::Copy, 16, s))
                        .tip("C"),
                ],
            ),
            group(
                "Tools",
                "ZT",
                mark(32, s),
                vec![
                    tool(4, "Pencil", true, "P"),
                    tool(5, "Fill", false, "F"),
                    tool(6, "Text", false, "T"),
                    tool(7, "Eraser", false, "E"),
                    tool(8, "Picker", false, "K"),
                    tool(9, "Magnifier", false, "M"),
                ],
            ),
            group(
                "Colors",
                "ZO",
                Icon::Swatch(Color::rgb(0xFF, 0x80, 0x00)),
                vec![
                    b(10, "Color 1", Kind::Toggle(true))
                        .size(Size::Large)
                        .icon(Icon::Swatch(Color::rgb(0, 0, 0)))
                        .tip("1"),
                    b(11, "Color 2", Kind::Toggle(false))
                        .size(Size::Large)
                        .icon(Icon::Swatch(Color::rgb(0xFF, 0xFF, 0xFF)))
                        .tip("2"),
                    b(
                        12,
                        "Colors",
                        Kind::Swatches {
                            colors: palette,
                            cols: 6,
                        },
                    ),
                ],
            ),
        ],
    };
    let view = Tab {
        label: "View".into(),
        tip: "V".into(),
        groups: vec![
            group(
                "Zoom",
                "ZZ",
                mark(32, s),
                vec![
                    b(13, "Zoom in", Kind::Button)
                        .size(Size::Large)
                        .icon(mark(32, s))
                        .tip("I"),
                    b(14, "Zoom out", Kind::Button)
                        .size(Size::Large)
                        .icon(mark(32, s))
                        .tip("O"),
                ],
            ),
            group(
                "Show or hide",
                "ZH",
                mark(32, s),
                vec![
                    b(15, "Status bar", Kind::Check(true)).tip("S"),
                    b(16, "Gridlines", Kind::Check(false)).tip("G"),
                    b(17, "Text toolbar", Kind::Check(false))
                        .enabled(false)
                        .tip("T"),
                ],
            ),
        ],
    };
    let mut rb = Ribbon::new("File", vec![MenuItem::item("New")], vec![home, view]);
    rb.app_tip = "F".into();
    rb.quick = vec![
        b(20, "Save", Kind::Button).icon(mark(16, s)).tip("1"),
        b(21, "Undo", Kind::Button).icon(mark(16, s)).tip("2"),
    ];
    rb
}

fn looks() -> Vec<(String, Theme)> {
    let mut out = vec![("Classic".to_string(), Theme::default())];
    for mode in reprisekit::glass::Mode::ALL {
        let g = reprisekit::glass::Settings {
            mode,
            ..Default::default()
        };
        let t = interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        out.push((format!("Glass {mode:?}"), t));
    }
    out
}

fn lay(rb: &Ribbon, w: i32, theme: &Theme, text: &TextRenderer) -> Layout {
    let cm = theme.controls();
    let r = Rect::new(0, 0, w, 0);
    ribbon::layout(rb, r, text, theme.fonts.size_px, &cm)
}

/// The states shown, each with its width; `s` draws the icons.
fn states(theme: &Theme, text: &TextRenderer, s: i32) -> Vec<(&'static str, Ribbon, i32)> {
    let cx = MenuCtx {
        text,
        theme,
        px: theme.fonts.size_px,
        within: Rect::new(0, 0, 4000, 4000),
    };
    let press = |rb: &mut Ribbon, l: &Layout, r: Rect| {
        let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
        let at = Click {
            x,
            y,
            time: 0,
            double_ms: 0,
        };
        rb.press(l, x, y, false, at, &cx);
    };
    let with = |name, w: i32, f: &dyn Fn(&mut Ribbon, &Layout)| {
        let mut rb = sample(s);
        let l = lay(&rb, w, theme, text);
        f(&mut rb, &l);
        (name, rb, w)
    };
    vec![
        with("rest", WIDE, &|_, _| {}),
        with("Cut hot", WIDE, &|rb, _| {
            rb.hot = Some(Target::Command {
                group: 0,
                command: 1,
                piece: ribbon::Piece::Main,
            })
        }),
        with("View tab", WIDE, &|rb, _| rb.current = 1),
        with("key tips", WIDE, &|rb, _| {
            rb.alt();
        }),
        with("Home's tips", WIDE, &|rb, l| {
            rb.alt();
            rb.key(l, Key::Char('h'), &cx);
        }),
        with("folded", NARROW, &|_, _| {}),
        with("folded open", NARROW, &|rb, l| {
            if let Some(g) = l.groups.iter().position(|g| g.folded) {
                press(rb, l, l.groups[g].bounds);
            }
        }),
        with("minimized", WIDE, &|rb, _| rb.minimized = true),
        with("tab's drawer", WIDE, &|rb, _| {
            rb.minimized = true;
            let l = lay(rb, WIDE, theme, text);
            press(rb, &l, l.tabs[0]);
        }),
    ]
}

pub fn render(s: i32) -> Canvas {
    let looks = looks();
    let one = TextRenderer::load(&looks[0].1.fonts);
    let row_h = lay(&sample(1), WIDE, &looks[0].1, &one).bounds.height + BELOW + 8;
    let n = states(&looks[0].1, &one, 1).len() as i32;
    let col_w = LABEL_W + WIDE + 16;
    let (w, h) = (looks.len() as i32 * col_w, 20 + n * row_h);
    let mut c = super::blurred_stripes(w * s, h * s);
    let head = TextRenderer::load(&FontConfig::default());
    let white = Color::rgb(0xFF, 0xFF, 0xFF);
    for (j, (name, base)) in looks.iter().enumerate() {
        let x0 = j as i32 * col_w;
        let r = Rect::new(x0 + LABEL_W, 2, WIDE, 16).scaled(s);
        head.draw(&mut c, r, name, true, white, Align::Left, 11 * s as u32);
        let one = TextRenderer::load(&base.fonts);
        let theme = base.scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        for (i, (label, rb, rw)) in states(base, &one, s).into_iter().enumerate() {
            let y = 20 + i as i32 * row_h;
            let r = Rect::new(x0 + 4, y + 6, LABEL_W - 8, 16).scaled(s);
            head.draw(&mut c, r, label, true, white, Align::Left, 11 * s as u32);
            let l = lay(&rb, rw, base, &one);
            let mut tile = Canvas::new((WIDE * s) as u32, ((l.bounds.height + BELOW) * s) as u32);
            ribbon::draw(
                &mut tile,
                &text,
                &theme.paint(),
                &rb,
                &l,
                theme.fonts.size_px,
            );
            rb.draw_popups(&mut tile, &theme, &text);
            c.blit_over((x0 + LABEL_W) * s, y * s, &tile);
        }
    }
    c
}
