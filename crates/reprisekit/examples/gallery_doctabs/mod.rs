//! Document tab strips in every look, Blue scheme and state, Glass light and dark, written to
//! `target/reprisekit-gallery-doc-tabs@<scale>.png`.

use crate::interfaces;
use reprisekit::controls::tabstrip::{self, AdderPart, ArrowPart, DocHit, Drag, TabStrip};
use reprisekit::interface::Interface;
use reprisekit::look;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{Align, TextRenderer};
use reprisekit::theme::{Color, FontConfig, TextUnits, Theme};

const STRIP_W: i32 = 330;
const ROW_H: i32 = 40;

fn states() -> Vec<(&'static str, TabStrip)> {
    let labels = ["~/projects", "htop", "ssh box"].map(String::from).to_vec();
    let base = TabStrip::document(labels, 0);
    let with = |f: &dyn Fn(&mut TabStrip)| {
        let mut s = base.clone();
        f(&mut s);
        s
    };
    vec![
        ("open, closed", base.clone()),
        ("hot tab", with(&|s| s.hot = Some(1))),
        (
            "hot close",
            with(&|s| {
                s.hot = Some(2);
                s.hot_close = Some(2);
            }),
        ),
        (
            "held close",
            with(&|s| {
                s.hot_close = Some(0);
                s.held = Some(DocHit::Close(0));
            }),
        ),
        ("+ hot", with(&|s| s.hot_adder = Some(AdderPart::Add))),
        (
            "menu held",
            with(&|s| {
                s.hot_adder = Some(AdderPart::Menu);
                s.held = Some(DocHit::Menu);
            }),
        ),
        (
            "dragged",
            with(&|s| {
                s.dragging = Some(Drag {
                    tab: 0,
                    grab: 20,
                    x: 110,
                })
            }),
        ),
        (
            "+ alone",
            with(&|s| {
                s.adder_menu = false;
                s.hot_adder = Some(AdderPart::Add);
            }),
        ),
        ("icons", with(&|s| s.icons = vec![Some(folder(1)); 3])),
        ("many", many(None, false)),
        ("arrow hot", many(Some(ArrowPart::Forward), false)),
        ("arrow held", many(Some(ArrowPart::Forward), true)),
    ]
}

/// Twelve tabs, more than fit, the fourth open, scroll arrow `hot` lit and `held`.
fn many(hot: Option<ArrowPart>, held: bool) -> TabStrip {
    let mut s = TabStrip::document((0..12).map(|i| format!("shell {i}")).collect(), 3);
    s.hot_arrow = hot;
    s.held = held.then_some(DocHit::Forward);
    s
}

/// A folder icon 16 px square at scale `s`, on a canvas at scale 1 as the strips' device px are.
fn folder(s: i32) -> Canvas {
    reprisekit::art::standin::draw(&["folder"], tabstrip::DOC_ICON * s, 1)
}

fn looks() -> Vec<(String, Theme, bool)> {
    let mut out = vec![("Classic".to_string(), interfaces::classic(), false)];
    for v in reprisekit::blue::Variant::ALL {
        out.push((v.name().to_string(), interfaces::blue_theme(v), false));
    }
    for mode in [
        reprisekit::glass::Mode::Light,
        reprisekit::glass::Mode::Dark,
    ] {
        let g = reprisekit::glass::Settings {
            mode,
            ..Default::default()
        };
        let t = interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        out.push((format!("Glass {mode:?}"), t.clone(), true));
        out.push((format!("Glass {mode:?} off glass"), t, false));
    }
    for mode in [
        reprisekit::glass::Mode::Light,
        reprisekit::glass::Mode::Dark,
    ] {
        let g = reprisekit::glass::Settings {
            mode,
            style: reprisekit::glass::Style::Onyx,
            ..Default::default()
        };
        let t = interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        out.push((format!("Onyx {mode:?}"), t, false));
    }
    out
}

pub fn render(s: i32) -> Canvas {
    let looks = looks();
    let states = states();
    let label_w = 140;
    let grown = |u: TextUnits| tabstrip::doc_height(u) - tabstrip::doc_height(TextUnits::ONE);
    let row_h = ROW_H + looks.iter().map(|l| grown(l.1.text)).max().unwrap_or(0);
    let strip_w = looks
        .iter()
        .map(|l| l.1.text.len(STRIP_W))
        .max()
        .unwrap_or(STRIP_W);
    let (w, h) = (
        label_w + states.len() as i32 * (strip_w + 10),
        20 + looks.len() as i32 * row_h,
    );
    let mut c = super::blurred_stripes(w * s, h * s);
    let head = TextRenderer::load(&FontConfig::default());
    for (j, (name, _)) in states.iter().enumerate() {
        let r = Rect::new(label_w + j as i32 * (strip_w + 10), 2, strip_w, 16).scaled(s);
        head.draw(
            &mut c,
            r,
            name,
            true,
            Color::rgb(0xFF, 0xFF, 0xFF),
            Align::Left,
            11 * s as u32,
        );
    }
    for (i, (name, base, on_glass)) in looks.iter().enumerate() {
        let y = 20 + i as i32 * row_h;
        let r = Rect::new(4, y, label_w - 8, 22).scaled(s);
        head.draw(
            &mut c,
            r,
            name,
            true,
            Color::rgb(0xFF, 0xFF, 0xFF),
            Align::Left,
            11 * s as u32,
        );
        let one = TextRenderer::load(&base.fonts);
        let theme = base.scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        for (j, (_, strip)) in states.iter().enumerate() {
            let mut strip = strip.clone();
            for icon in strip.icons.iter_mut().flatten() {
                *icon = folder(s);
            }
            let strip = &strip;
            let x = label_w + j as i32 * (strip_w + 10);
            let area = Rect::new(x, y, strip_w, tabstrip::doc_height(base.text));
            let client = Rect::new(x, y, strip_w, row_h - 4);
            if *on_glass {
                look::draw_client_glass(&mut c, &theme, client.scaled(s), client.height * s, false);
            } else {
                c.fill_rect(client.scaled(s), p.cs.button_face);
            }
            let term = Rect::new(x, area.bottom(), strip_w, client.bottom() - area.bottom());
            c.fill_rect(term.scaled(s), Color::rgb(0x0C, 0x0C, 0x0C));
            let l = tabstrip::doc_layout(&one, base.fonts.size_px, strip, area, base.text);
            tabstrip::doc_draw(&mut c, &text, &p, strip, &l, *on_glass, theme.fonts.size_px);
        }
    }
    c
}
