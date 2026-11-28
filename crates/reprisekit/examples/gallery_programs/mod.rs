//! Calculator, Character Map and the Color dialog in Classic, Blue and Glass light and dark,
//! written to `target/reprisekit-gallery-calculator@<scale>.png`, `-charmap@<scale>.png` and
//! `-colordlg@<scale>.png`.

use crate::interfaces;
use reprisekit::controls::calculator::{self, Calc, Input, Mode};
use reprisekit::interface::Interface;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{Align, TextRenderer};
use reprisekit::theme::{Color, FontConfig, Theme};

fn looks() -> Vec<(String, Theme)> {
    let mut out = vec![
        ("Classic".to_string(), interfaces::classic()),
        (
            "Blue".to_string(),
            interfaces::blue_theme(reprisekit::blue::Variant::ALL[0]),
        ),
    ];
    for mode in [
        reprisekit::glass::Mode::Light,
        reprisekit::glass::Mode::Dark,
    ] {
        let g = reprisekit::glass::Settings {
            mode,
            ..Default::default()
        };
        let t = interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        out.push((format!("Glass {mode:?}"), t));
    }
    out
}

fn fed(mode: Mode, keys: &str) -> Calc {
    let mut calc = Calc::new(mode);
    for ch in keys.chars() {
        let sym = if ch == '\n' { 0xff0d } else { ch as u32 };
        if let Some(i) = calculator::input_for(sym, Some(ch).filter(|c| *c != '\n'), false) {
            calc.input(i);
        }
    }
    calc
}

/// The key sampler's width: one key per state.
const KEYS_W: i32 = 4 * 46;

/// Each tint's key at rest, under the pointer, held and greyed, on the look's calculator face.
fn calc_keys(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &reprisekit::look::Paint,
    (x, y): (i32, i32),
    h: i32,
    px: u32,
) {
    use reprisekit::look::widgets::{CalcKey, Interaction, draw_calc_face, draw_calc_key};
    let s = p.s;
    c.fill_rect(Rect::new(x, y, KEYS_W, h).scaled(s), p.cs.button_face);
    draw_calc_face(c, p, Rect::new(x, y, KEYS_W, h).scaled(s));
    let states = [
        (Interaction::Idle, true),
        (Interaction::Hot, true),
        (Interaction::Pressed, true),
        (Interaction::Idle, false),
    ];
    for (row, (key, label)) in [
        (CalcKey::Digit, "7"),
        (CalcKey::Operator, "+"),
        (CalcKey::Memory, "MS"),
    ]
    .into_iter()
    .enumerate()
    {
        for (col, (ptr, enabled)) in states.into_iter().enumerate() {
            let r = Rect::new(x + 6 + col as i32 * 44, y + 8 + row as i32 * 34, 38, 28).scaled(s);
            draw_calc_key(c, text, p, r, label, key, false, ptr, enabled, false, px);
        }
    }
}

/// Each look's row: Standard with an operation in progress and the memory set, Scientific
/// with its history, and the key sampler.
pub fn calculator(s: i32) -> Canvas {
    let mut standard = fed(Mode::Standard, "1250*3+");
    standard.input(Input::MemStore);
    let scientific = fed(Mode::Scientific, "2^10\n(1+2)*3\n30s");
    let shown = [(standard, false), (scientific, true)];
    let label_w = 90;
    let widths: Vec<i32> = shown
        .iter()
        .map(|(c, h)| calculator::client(c.mode, *h).0)
        .collect();
    let ch = calculator::client(Mode::Standard, false).1;
    let looks = looks();
    let w = label_w + widths.iter().map(|w| w + 10).sum::<i32>() + KEYS_W;
    let h = looks.len() as i32 * (ch + 10);
    let mut c = super::blurred_stripes(w * s, h * s);
    let head = TextRenderer::load(&FontConfig::default());
    for (i, (name, base)) in looks.iter().enumerate() {
        let y = i as i32 * (ch + 10);
        head.draw(
            &mut c,
            Rect::new(4, y + 4, label_w - 8, 16).scaled(s),
            name,
            true,
            Color::rgb(0xFF, 0xFF, 0xFF),
            Align::Left,
            11 * s as u32,
        );
        let theme = base.scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        let mut x = label_w;
        for ((calc, history), cw) in shown.iter().zip(&widths) {
            let f = calculator::form(calc, *history);
            let mut d = Canvas::new((cw * s) as u32, (ch * s) as u32);
            d.fill_rect(d.bounds(), p.cs.button_face);
            calculator::draw(&mut d, &text, &p, &f, calc, theme.fonts.size_px);
            c.blit_canvas(x * s, y * s, &d);
            x += cw + 10;
        }
        calc_keys(&mut c, &text, &p, (x, y), ch, theme.fonts.size_px);
    }
    c
}

/// Character Map in each look, its grid in the UI font with a character picked.
pub fn charmap(s: i32) -> Canvas {
    use reprisekit::controls::charmap::{self, CharMap};
    let (cw, ch) = charmap::CLIENT;
    let looks = looks();
    let label_w = 90;
    let mut map = CharMap::new(
        ('!'..='~')
            .chain('\u{a0}'..='\u{24f}')
            .chain('\u{2190}'..='\u{21ff}'),
    );
    map.pick_char('&');
    let fonts = vec![FontConfig::default().family[0].clone()];
    let mut f = charmap::form(&fonts, 0, &map);
    charmap::append(&mut f, 'é');
    charmap::append(&mut f, '→');
    let cols = 2;
    let rows = looks.len().div_ceil(cols) as i32;
    let (w, h) = (cols as i32 * (label_w + cw + 10), rows * (ch + 10));
    let mut c = super::blurred_stripes(w * s, h * s);
    let head = TextRenderer::load(&FontConfig::default());
    for (i, (name, base)) in looks.iter().enumerate() {
        let x = (i % cols) as i32 * (label_w + cw + 10);
        let y = (i / cols) as i32 * (ch + 10);
        head.draw(
            &mut c,
            Rect::new(x + 4, y + 4, label_w - 8, 16).scaled(s),
            name,
            true,
            Color::rgb(0xFF, 0xFF, 0xFF),
            Align::Left,
            11 * s as u32,
        );
        let theme = base.scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        let mut d = Canvas::new((cw * s) as u32, (ch * s) as u32);
        d.fill_rect(d.bounds(), p.cs.button_face);
        charmap::draw_window(
            &mut d,
            &text,
            &text,
            &p,
            &f,
            &map,
            true,
            theme.fonts.size_px,
        );
        c.blit_canvas((x + label_w) * s, y * s, &d);
    }
    c
}

/// The Color dialog in each look: narrow on a basic colour, then widened with a custom colour
/// picked and the field, bar and spinners showing.
pub fn colordlg(s: i32) -> Canvas {
    use reprisekit::controls::colordlg::{self, BASIC, CUSTOM, ColorDlg, Grid, Well};
    let white = Color::rgb(0xFF, 0xFF, 0xFF);
    let narrow = ColorDlg::new(BASIC[13], [white; CUSTOM]);
    let mut custom = [white; CUSTOM];
    custom[0] = Color::rgb(0x12, 0x80, 0x40);
    custom[1] = Color::rgb(0xE0, 0x60, 0x20);
    let mut wide = ColorDlg::new(BASIC[0], custom);
    wide.expand();
    wide.pick(Well {
        grid: Grid::Custom,
        i: 1,
    });
    let label_w = 90;
    let (nw, ch) = colordlg::CLIENT_NARROW;
    let ww = colordlg::CLIENT_WIDE.0;
    let looks = looks();
    let w = label_w + nw + 10 + ww + 10;
    let h = looks.len() as i32 * (ch + 10);
    let mut c = super::blurred_stripes(w * s, h * s);
    let head = TextRenderer::load(&FontConfig::default());
    for (i, (name, base)) in looks.iter().enumerate() {
        let y = i as i32 * (ch + 10);
        head.draw(
            &mut c,
            Rect::new(4, y + 4, label_w - 8, 16).scaled(s),
            name,
            true,
            Color::rgb(0xFF, 0xFF, 0xFF),
            Align::Left,
            11 * s as u32,
        );
        let theme = base.scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        let mut x = label_w;
        for dlg in [&narrow, &wide] {
            let (dw, dh) = colordlg::client(dlg);
            let f = colordlg::form(dlg);
            let mut d = Canvas::new((dw * s) as u32, (dh * s) as u32);
            d.fill_rect(d.bounds(), p.cs.button_face);
            colordlg::draw_window(&mut d, &text, &p, &f, dlg, theme.fonts.size_px);
            c.blit_canvas(x * s, y * s, &d);
            x += dw + 10;
        }
    }
    c
}
