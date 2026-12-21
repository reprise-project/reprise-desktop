//! The menu bar under a window's caption: a 20 px strip with the titles side by
//! side, the open title sunken and its popup hanging from the frame's
//! bottom-left. Access-key underlines show while Alt or F10 holds the bar or
//! the window's cues show them.
//! Looks with flat menus ([`crate::style::Style::flat_menus`]) or menu bar parts
//! ([`Part::MenuBar`], [`Part::MenuBarItem`]) draw hot and open titles their own
//! way, one title lit at a time; on an unfocused window the titles ink grey and
//! still light under the pointer, as the command bar's buttons do.

use crate::access::{self, Tree, accesskit};
use crate::controls::hosted::{Anchor, Hosted, Spot};
use crate::look::Paint;
use crate::metrics::{ControlMetrics, MenuTitles};
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::style::{Part, State};
use crate::text::split_mnemonic;
use crate::text::{Align, TextRenderer};
use crate::theme::Color;
use accesskit::{NodeId, Role};

pub const BAR_H: i32 = 20;

/// A window's own menu bar, tall, in a look with controls `cm` (grown with the text).
pub fn bar_h(cm: &ControlMetrics) -> i32 {
    cm.menubar.plain.bar_h
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Title {
    pub label: String,
    pub mnemonic: Option<usize>,
}

impl Title {
    pub fn new(label: &str) -> Title {
        let (label, mnemonic) = split_mnemonic(label);
        Title { label, mnemonic }
    }

    pub fn access_key(&self) -> Option<char> {
        let ch = match self.mnemonic {
            Some(i) => self.label.chars().nth(i),
            None => self.label.chars().next(),
        };
        ch.and_then(|c| c.to_lowercase().next())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub bar: Rect,
    pub frames: Vec<Rect>,
    /// What the menus fit their width to and stay inside: under the bar, as wide as it, unless
    /// [`Layout::reaching`] says otherwise.
    pub within: Rect,
}

impl Layout {
    pub fn compute(
        text: &TextRenderer,
        px: u32,
        client: Rect,
        titles: &[Title],
        m: &MenuTitles,
    ) -> Layout {
        let bar = Rect::new(client.x, client.y, client.width, m.bar_h);
        let mut x = bar.x + m.first_x;
        let frames = titles
            .iter()
            .map(|t| {
                let w = text.measure(&t.label, false, px) + 2 * m.pad;
                let r = Rect::new(x, bar.y + m.frame_y, w, m.frame_h);
                x += w;
                r
            })
            .collect();
        let within = Rect::new(bar.x, bar.y, bar.width, i32::MAX / 4);
        Layout {
            bar,
            frames,
            within,
        }
    }

    /// The layout with its menus fitting `within` instead: a host showing them on popups
    /// passes the area a popup may cover.
    pub fn reaching(self, within: Rect) -> Layout {
        Layout { within, ..self }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<usize> {
        self.frames.iter().position(|r| r.contains(x, y))
    }

    pub fn popup_origin(&self, i: usize) -> (i32, i32) {
        let r = self.frames[i];
        (r.x, r.bottom())
    }
}

/// Draw the bar: `open` is the sunken title, `hot` the one under the pointer,
/// `underline` whether access keys show. A `banded` bar sits in a rebar band
/// that paints the strip behind it.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    lay: &Layout,
    titles: &[Title],
    open: Option<usize>,
    hot: Option<usize>,
    underline: bool,
    banded: bool,
    px: u32,
) {
    draw_on(
        c, text, p, lay, titles, open, hot, underline, banded, None, px,
    );
}

/// [`draw`]; with `glass`, over clear glass: no strip, and titles at rest inked in it.
#[allow(clippy::too_many_arguments)]
fn draw_on(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    lay: &Layout,
    titles: &[Title],
    open: Option<usize>,
    hot: Option<usize>,
    underline: bool,
    banded: bool,
    glass: Option<Color>,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let flat = p.look.style().is_some_and(|st| st.flat_menus);
    let strip = !banded && glass.is_none();
    let bm = p.look.controls_at_100().menubar;
    let m = bm.titles(banded);
    let (pad, dy) = (m.pad, m.text_dy);
    if let Some(st) = p.look.style()
        && st.has_parts(&[Part::MenuBar, Part::MenuBarItem])
    {
        return draw_framed(
            c, text, p, st, lay, titles, open, hot, underline, banded, glass, px,
        );
    }
    if strip {
        let face = if flat { cs.menu_bar } else { cs.button_face };
        c.fill_rect(lay.bar.scaled(s), face);
    }
    if strip && bm.line > 0 {
        let b = lay.bar;
        let line = Rect::new(b.x, b.bottom() - bm.line, b.width, bm.line);
        c.fill_rect(line.scaled(s), cs.window);
    }
    let lit = open.or(hot);
    for (i, (t, r)) in titles.iter().zip(&lay.frames).enumerate() {
        let r = r.scaled(s);
        let mut ink = match glass {
            Some(ink) => ink,
            None if flat && !p.active => cs.button_shadow,
            None => cs.menu_text,
        };
        let mut o = 0;
        if flat && lit == Some(i) {
            crate::look::widgets::draw_menu_title_lit(c, p, r);
            ink = cs.hilight_text;
        } else if !flat && open == Some(i) {
            c.edge_t(r, EdgeStyle::ButtonSunken, cs, s);
            o = s;
        }
        let tr = Rect::new(
            r.x + pad * s + o,
            r.y + dy * s + o,
            r.width - 2 * pad * s,
            r.height,
        );
        text.draw(c, tr, &t.label, false, ink, Align::Left, px);
        if let (true, Some(m)) = (underline, t.mnemonic)
            && let Some(baseline) = text.baseline(tr, false, px)
        {
            let (dx, w) = text.span(&t.label, m, false, px);
            c.fill_rect(Rect::new(tr.x + dx, baseline + s, w, s), ink);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_framed(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    st: &crate::style::Style,
    lay: &Layout,
    titles: &[Title],
    open: Option<usize>,
    hot: Option<usize>,
    underline: bool,
    banded: bool,
    glass: Option<Color>,
    px: u32,
) {
    use crate::look::styled::menu as look;
    let Paint { cs, s, .. } = *p;
    let m = *p.look.controls_at_100().menubar.titles(banded);
    if !banded && glass.is_none() {
        look::draw_bar(st, c, lay.bar.scaled(s), s);
    }
    let rest = if p.active { cs.menu_text } else { cs.gray_text };
    let lit = |state| st.text_color(Part::MenuBarItem, state).unwrap_or(rest);
    let hot = hot.filter(|_| open.is_none());
    for (i, (t, r)) in titles.iter().zip(&lay.frames).enumerate() {
        let r = r.scaled(s);
        let ink = if open == Some(i) {
            look::draw_title(st, c, r, State::Pressed, s);
            lit(State::Pressed)
        } else if hot == Some(i) {
            look::draw_title(st, c, r, State::Hot, s);
            lit(State::Hot)
        } else {
            glass.unwrap_or(rest)
        };
        let tr = Rect::new(
            r.x + m.pad * s,
            r.y + m.text_dy * s,
            r.width - 2 * m.pad * s,
            r.height,
        );
        text.draw(c, tr, &t.label, false, ink, Align::Left, px);
        if let (true, Some(m)) = (underline, t.mnemonic)
            && let Some(baseline) = text.baseline(tr, false, px)
        {
            let (dx, w) = text.span(&t.label, m, false, px);
            c.fill_rect(Rect::new(tr.x + dx, baseline + s, w, s), ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;
    use crate::theme::{FontConfig, Theme};

    #[test]
    fn titles_sit_side_by_side_from_two_px_in() {
        let text = TextRenderer::load(&FontConfig::default());
        let px = Theme::default().fonts.size_px;
        let titles: Vec<Title> = ["&File", "&Edit", "F&ormat", "&View", "&Help"]
            .iter()
            .map(|t| Title::new(t))
            .collect();
        assert_eq!(titles[2].mnemonic, Some(1));
        assert_eq!(titles[2].access_key(), Some('o'));
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 200),
            &titles,
            &MenuTitles::CLASSIC,
        );
        assert_eq!(lay.bar, Rect::new(0, 0, 300, BAR_H));
        let file = lay.frames[0];
        assert_eq!((file.x, file.y, file.height), (2, 1, 18));
        assert_eq!(file.width, text.measure("File", false, px) + 14);
        assert_eq!(lay.frames[1].x, file.right());
        assert_eq!(lay.hit(file.x + 3, 5), Some(0));
        assert_eq!(lay.hit(file.right() + 1, 5), Some(1));
        assert_eq!(lay.hit(5, 25), None);
        assert_eq!(lay.popup_origin(0), (file.x, 19));
    }

    /// A bar laid out with controls grown to 200% text is taller by the text's growth, its title
    /// frames with it, a pixel down as at 100%; the open title's sunken frame spans the grown
    /// frame.
    #[test]
    fn a_grown_bar_and_its_titles_grow_with_the_text() {
        let text = TextRenderer::load(&FontConfig::default());
        let titles = [Title::new("&File"), Title::new("&Edit")];
        let u = crate::theme::TextUnits::new(22, 11);
        let cm = ControlMetrics::CLASSIC.grown(u);
        assert_eq!(bar_h(&cm), 40);
        let lay = Layout::compute(
            &text,
            22,
            Rect::new(0, 0, 300, 200),
            &titles,
            cm.menubar.titles(false),
        );
        assert_eq!(lay.bar, Rect::new(0, 0, 300, 40));
        let file = lay.frames[0];
        assert_eq!((file.x, file.y, file.height), (2, 1, 38));
        assert_eq!(file.width, text.measure("File", false, 22) + 14);
        assert_eq!(lay.popup_origin(0), (2, 39));
        let theme = Theme::default().with_form_text(200);
        let mut c = Canvas::new(300, 40);
        draw(
            &mut c,
            &text,
            &theme.paint(),
            &lay,
            &titles,
            Some(0),
            None,
            false,
            false,
            22,
        );
        let cs = &theme.colors;
        assert_eq!(c.get(file.x, file.y), cs.button_shadow.argb());
        assert_eq!(
            c.get(file.x + 2, file.bottom() - 1),
            cs.button_hilight.argb()
        );
        assert_eq!(c.get(file.x, file.bottom()), cs.button_face.argb());
        assert_eq!(bar_h(&ControlMetrics::CLASSIC), BAR_H);
    }

    #[test]
    fn an_unfocused_blue_bar_greys_its_titles() {
        use crate::blue::Variant;
        use crate::theme::Color;
        let text = TextRenderer::load(&FontConfig::default());
        let titles = [Title::new("&File"), Title::new("&Edit")];
        let inks = |theme: &Theme, active: bool, banded: bool| {
            let px = theme.fonts.size_px;
            let lay = Layout::compute(
                &text,
                px,
                Rect::new(0, 0, 200, BAR_H),
                &titles,
                &MenuTitles::CLASSIC,
            );
            let mut c = Canvas::new(200, BAR_H as u32);
            c.fill_rect(c.bounds(), Color::rgb(1, 2, 3));
            let p = Paint {
                active,
                ..theme.paint()
            };
            draw(
                &mut c, &text, &p, &lay, &titles, None, None, false, banded, px,
            );
            let mut seen = std::collections::HashSet::new();
            for y in 0..BAR_H {
                for x in 0..200 {
                    seen.insert(c.get(x, y));
                }
            }
            seen
        };
        for v in [
            Variant::Blue,
            Variant::Olive,
            Variant::Silver,
            Variant::Steel,
        ] {
            let theme = crate::interfaces::blue_theme(v);
            let grey = theme.colors.button_shadow;
            for banded in [false, true] {
                let off = inks(&theme, false, banded);
                assert!(off.contains(&grey.argb()), "{v:?} banded {banded}");
                assert!(!off.contains(&0xFF00_0000), "{v:?}: no black");
                let on = inks(&theme, true, banded);
                assert!(on.contains(&0xFF00_0000), "{v:?}: black with the focus");
                assert!(!on.contains(&grey.argb()), "{v:?}: no grey with the focus");
            }
        }
        let classic = Theme::default();
        assert!(inks(&classic, false, false).contains(&0xFF00_0000));
    }

    #[test]
    fn open_title_is_sunken_with_its_text_shifted() {
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let cs = &theme.colors;
        let px = theme.fonts.size_px;
        let titles = vec![Title::new("&File"), Title::new("&Edit")];
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 200, 40),
            &titles,
            &MenuTitles::CLASSIC,
        );
        let mut closed = Canvas::new(200, 40);
        draw(
            &mut closed,
            &text,
            &classic_paint(cs, 1),
            &lay,
            &titles,
            None,
            None,
            false,
            false,
            px,
        );
        let mut open = Canvas::new(200, 40);
        draw(
            &mut open,
            &text,
            &classic_paint(cs, 1),
            &lay,
            &titles,
            Some(0),
            None,
            true,
            false,
            px,
        );
        let f = lay.frames[0];
        assert_eq!(closed.get(f.x, f.y), cs.button_face.argb());
        assert_eq!(open.get(f.x, f.y), cs.button_shadow.argb());
        assert_eq!(
            open.get(f.right() - 1, f.bottom() - 1),
            cs.button_hilight.argb()
        );
        let ink = |c: &Canvas| {
            (f.x..f.right())
                .flat_map(|x| (f.y..f.bottom()).map(move |y| (x, y)))
                .filter(|&(x, y)| c.get(x, y) == cs.menu_text.argb())
                .min()
                .unwrap()
        };
        let (cx, cy) = ink(&closed);
        let (ox, oy) = ink(&open);
        assert_eq!((ox, oy), (cx + 1, cy + 1));
        let under = |c: &Canvas| {
            (f.y..f.bottom())
                .filter(|&y| {
                    (f.x..f.right())
                        .filter(|&x| c.get(x, y) == cs.menu_text.argb())
                        .count()
                        >= 5
                })
                .count()
        };
        assert!(under(&open) > under(&closed));
    }

    #[test]
    fn a_flat_bar_lights_its_hot_and_open_titles_in_hilight() {
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        for v in crate::blue::Variant::ALL {
            let theme = crate::interfaces::blue_theme(v);
            let (cs, px) = (&theme.colors, theme.fonts.size_px);
            let titles = vec![Title::new("&File"), Title::new("&View")];
            let lay = Layout::compute(
                &text,
                px,
                Rect::new(0, 0, 200, 40),
                &titles,
                &MenuTitles::CLASSIC,
            );
            let band = crate::theme::Color::rgb(0xF3, 0xF4, 0xF5);
            let paint_in = |open, hot, banded| {
                let mut c = Canvas::new(200, 40);
                c.fill_rect(Rect::new(0, 0, 200, 40), band);
                draw(
                    &mut c,
                    &text,
                    &theme.paint(),
                    &lay,
                    &titles,
                    open,
                    hot,
                    false,
                    banded,
                    px,
                );
                c
            };
            let paint = |open, hot| paint_in(open, hot, false);
            let banded = paint_in(None, Some(1), true);
            assert_eq!(
                banded.get(0, 0),
                band.argb(),
                "{v:?}: a banded bar leaves the band"
            );
            assert_eq!(
                banded.get(lay.frames[1].x, lay.frames[1].y),
                cs.hilight.argb()
            );
            let f = lay.frames[1];
            let ink = |c: &Canvas, col: crate::theme::Color| {
                (f.x..f.right())
                    .flat_map(|x| (f.y..f.bottom()).map(move |y| (x, y)))
                    .filter(|&(x, y)| c.get(x, y) == col.argb())
                    .min()
            };
            let rest = paint(None, None);
            assert_eq!(rest.get(0, 0), cs.menu_bar.argb(), "{v:?}: the bar");
            assert_eq!(
                rest.get(f.x, f.y),
                cs.menu_bar.argb(),
                "{v:?}: a title at rest"
            );
            for (open, hot) in [(None, Some(1)), (Some(1), None), (Some(1), Some(0))] {
                let c = paint(open, hot);
                for (x, y) in [(f.x, f.y), (f.right() - 1, f.bottom() - 1)] {
                    assert_eq!(
                        c.get(x, y),
                        cs.hilight.argb(),
                        "{v:?} {open:?} {hot:?} at {x},{y}"
                    );
                }
                assert_eq!(
                    ink(&c, cs.hilight_text),
                    ink(&rest, cs.menu_text),
                    "{v:?} {open:?} {hot:?}: the ink stays put"
                );
                let file = lay.frames[0];
                assert_eq!(
                    c.get(file.x, file.y),
                    cs.menu_bar.argb(),
                    "{v:?}: File stays unlit"
                );
            }
        }
    }

    #[test]
    fn a_classic_bar_draws_no_hot_title() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let px = theme.fonts.size_px;
        let titles = vec![Title::new("&File"), Title::new("&View")];
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 200, 40),
            &titles,
            &MenuTitles::CLASSIC,
        );
        let paint = |hot| {
            let mut c = Canvas::new(200, 40);
            let p = classic_paint(&theme.colors, 1);
            draw(
                &mut c, &text, &p, &lay, &titles, None, hot, false, false, px,
            );
            c
        };
        assert!(paint(None) == paint(Some(1)));
    }

    #[test]
    fn blues_bars_place_their_titles() {
        let text = TextRenderer::load(&FontConfig::default());
        for v in crate::blue::Variant::ALL {
            let theme = crate::interfaces::blue_theme(v);
            let (cs, px) = (&theme.colors, theme.fonts.size_px);
            let cm = theme.look.controls_at_100();
            let mut bar = Bar::new(vec![("&File", vec![]), ("&Edit", vec![])]);
            let client = Rect::new(0, 0, 200, 40);
            let file_w = text.measure("File", false, px);

            let lay = bar.layout(&text, px, client, &cm);
            assert_eq!(lay.frames[0], Rect::new(0, 0, file_w + 12, 19), "{v:?}");
            assert_eq!(lay.frames[1].x, file_w + 12);
            let mut c = Canvas::new(200, 40);
            bar.draw(&mut c, &text, &theme, &lay);
            assert_eq!(c.get(100, 18), cs.menu_bar.argb(), "{v:?}: the bar");
            assert_eq!(c.get(100, BAR_H - 1), cs.window.argb(), "{v:?}: its line");

            bar.banded = true;
            let lay = bar.layout(&text, px, client, &cm);
            assert_eq!(lay.frames[0], Rect::new(2, 1, file_w + 16, 19), "{v:?}");
            let mut c = Canvas::new(200, 40);
            c.fill_rect(c.bounds(), cs.button_face);
            bar.draw(&mut c, &text, &theme, &lay);
            assert_eq!(
                c.get(100, BAR_H - 1),
                cs.button_face.argb(),
                "{v:?}: no line"
            );
        }
    }

    #[test]
    fn blues_title_text_sits_lower_in_a_band() {
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let theme = crate::interfaces::blue_theme(crate::blue::Variant::Blue);
        let (cs, px) = (&theme.colors, theme.fonts.size_px);
        let cm = theme.look.controls_at_100();
        let ink = |banded: bool| {
            let mut bar = Bar::new(vec![("&File", vec![])]);
            bar.banded = banded;
            let lay = bar.layout(&text, px, Rect::new(0, 0, 100, 40), &cm);
            let mut c = Canvas::new(100, 40);
            bar.draw(&mut c, &text, &theme, &lay);
            (0..100)
                .flat_map(|x| (0..20).map(move |y| (x, y)))
                .filter(|&(x, y)| c.get(x, y) == cs.menu_text.argb())
                .fold((i32::MAX, i32::MAX), |(ax, ay), (x, y)| {
                    (ax.min(x), ay.min(y))
                })
        };
        assert_eq!(ink(false), (6, 4));
        assert_eq!(ink(true), (10, 6));
    }

    #[test]
    fn a_flat_bar_doubles_at_scale_2() {
        let text = TextRenderer::load(&FontConfig::default());
        let titles = vec![Title::new(""), Title::new("")];
        let bar = Rect::new(2, 2, 60, BAR_H);
        let lay = Layout {
            bar,
            frames: vec![Rect::new(4, 3, 20, 18), Rect::new(24, 3, 20, 18)],
            within: bar,
        };
        let draw = |c: &mut Canvas, p: &Paint| {
            draw(c, &text, p, &lay, &titles, None, Some(1), false, false, 11)
        };
        assert!(crate::look::styled::fixture::blue_doubles_at_paint_scale_2(
            66, 26, draw
        ));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Activate,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Enter,
    Char(char, bool),
}

impl Key {
    /// The bar's key in keysym `sym` typing `utf8`: F10 arms the bar (Shift+F10 is the context
    /// menu's), an open menu's keys ([`MenuKey::from_keysym`]), and a letter or digit as an
    /// access key, `alt` saying whether Alt holds it.
    pub fn from_input(sym: u32, utf8: Option<&str>, shift: bool, alt: bool) -> Option<Key> {
        use crate::controls::menu::MenuKey;
        if sym == crate::textedit::keysym::F10 {
            return (!shift).then_some(Key::Activate);
        }
        Some(match MenuKey::from_keysym(sym, utf8)? {
            MenuKey::Up => Key::Up,
            MenuKey::Down => Key::Down,
            MenuKey::Left => Key::Left,
            MenuKey::Right => Key::Right,
            MenuKey::Home => Key::Home,
            MenuKey::End => Key::End,
            MenuKey::Enter => Key::Enter,
            MenuKey::Escape => Key::Escape,
            MenuKey::Char(c) => Key::Char(c, alt),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Ignored,
    Redraw,
    /// A press off the bar ended its keyboard mode: the window redraws and handles the press as
    /// if the bar were idle. Only [`Bar::press`] returns it.
    Passed,
    /// A row of a title's menu was chosen; `path` names it from the title's menu
    /// down (`[3, 1]` is the second row of row 3's submenu), `row` is `path[0]`.
    Chosen {
        title: usize,
        row: usize,
        path: Vec<usize>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bar {
    pub titles: Vec<Title>,
    pub menus: Vec<crate::controls::menu::MenuTree>,
    pub open: Option<usize>,
    pub active: Option<usize>,
    pub underline: bool,
    pub hot: Option<usize>,
    pub banded: bool,
    popup: Option<crate::controls::menu::PopupMenu>,
    /// A host shows the open menus on popups ([`Hosted`]): the bar's draw leaves them out.
    hosted: bool,
    /// The last pointer point the bar saw. A host may resend a motion at it (a compositor
    /// restoring pointer focus as a popup grab ends); only a move picks the title under it.
    pointer: Option<(i32, i32)>,
}

fn chosen(title: usize, path: Vec<usize>) -> Action {
    Action::Chosen {
        title,
        row: path[0],
        path,
    }
}

impl Bar {
    /// Row `r` of menu `t`, copied for a menu that offers the bar's rows elsewhere (a toolbar's
    /// », a command bar's drop), with `(t, r)` to run while it is a live entry.
    pub fn row(
        &self,
        t: usize,
        r: usize,
    ) -> (crate::controls::menu::MenuItem, Option<(usize, usize)>) {
        let item = self.menus[t][r].clone();
        let live = matches!(
            item,
            crate::controls::menu::MenuItem::Entry { enabled: true, .. }
        );
        (item, live.then_some((t, r)))
    }

    pub fn new<S: AsRef<str>>(entries: Vec<(S, Vec<crate::controls::menu::MenuItem>)>) -> Bar {
        Bar::with_trees(
            entries
                .into_iter()
                .map(|(t, m)| (t, crate::controls::menu::MenuTree::flat(m)))
                .collect(),
        )
    }

    pub fn with_trees<S: AsRef<str>>(entries: Vec<(S, crate::controls::menu::MenuTree)>) -> Bar {
        Bar {
            titles: entries
                .iter()
                .map(|(t, _)| Title::new(t.as_ref()))
                .collect(),
            menus: entries.into_iter().map(|(_, m)| m).collect(),
            open: None,
            active: None,
            underline: false,
            hot: None,
            banded: false,
            popup: None,
            hosted: false,
            pointer: None,
        }
    }

    pub fn layout(
        &self,
        text: &TextRenderer,
        px: u32,
        client: Rect,
        cm: &crate::metrics::ControlMetrics,
    ) -> Layout {
        let m = cm.menubar.titles(self.banded);
        Layout::compute(text, px, client, &self.titles, m)
    }

    pub fn hovered(&self) -> Option<usize> {
        self.popup.as_ref().and_then(|p| p.hovered())
    }

    pub fn is_active(&self) -> bool {
        self.open.is_some() || self.active.is_some()
    }

    /// Whether [`Bar::key`] on `key` opens a menu of the bar while none is open: a host fills the
    /// menus only then.
    pub fn opens(&self, key: Key) -> bool {
        if self.open.is_some() {
            return false;
        }
        match key {
            Key::Char(c, alt) => {
                let c = c.to_lowercase().next().unwrap_or(c);
                (alt || self.active.is_some())
                    && self.titles.iter().any(|t| t.access_key() == Some(c))
            }
            Key::Down | Key::Up | Key::Enter => self.active.is_some(),
            _ => false,
        }
    }

    pub fn close(&mut self) {
        self.open = None;
        self.active = None;
        self.underline = false;
        self.popup = None;
    }

    fn ctx<'a>(
        lay: &Layout,
        text: &'a TextRenderer,
        theme: &'a crate::theme::Theme,
        px: u32,
    ) -> crate::controls::menu::MenuCtx<'a> {
        crate::controls::menu::MenuCtx {
            text,
            theme,
            px,
            within: lay.within,
        }
    }

    pub fn open_title(
        &mut self,
        i: usize,
        lay: &Layout,
        text: &TextRenderer,
        m: &crate::theme::Theme,
        px: u32,
        by_keyboard: bool,
    ) {
        let cx = Bar::ctx(lay, text, m, px);
        let mut popup = crate::controls::menu::PopupMenu::open(
            &self.menus[i],
            lay.popup_origin(i),
            &cx,
            by_keyboard,
        );
        // The bar decides ([`Bar::underlined`]): arrowing on from a pointer-opened menu keeps them hidden.
        popup.keys = false;
        popup.set_anchor(Anchor::Below(lay.frames[i]));
        if self.hosted {
            popup.host();
        }
        self.popup = Some(popup);
        self.open = Some(i);
        self.active = Some(i);
        self.hot = None;
    }

    /// `key` into the bar. A rule for which key opens a menu goes into [`Bar::opens`] too.
    #[allow(clippy::too_many_arguments)]
    pub fn key(
        &mut self,
        key: Key,
        lay: &Layout,
        text: &TextRenderer,
        m: &crate::theme::Theme,
        px: u32,
    ) -> Action {
        use crate::controls::menu::{MenuAction, MenuKey};
        let n = self.titles.len();
        if n == 0 {
            return Action::Ignored;
        }
        let menu_key = match key {
            Key::Up => Some(MenuKey::Up),
            Key::Down => Some(MenuKey::Down),
            Key::Home => Some(MenuKey::Home),
            Key::End => Some(MenuKey::End),
            Key::Left => Some(MenuKey::Left),
            Key::Right => Some(MenuKey::Right),
            Key::Enter => Some(MenuKey::Enter),
            Key::Escape => Some(MenuKey::Escape),
            Key::Char(c, _) => Some(MenuKey::Char(c)),
            Key::Activate => None,
        };
        if let (Some(open), Some(mk)) = (self.open, menu_key) {
            let cx = Bar::ctx(lay, text, m, px);
            let tree = &self.menus[open];
            let popup = self.popup.as_mut().expect("a menu is open");
            match popup.key(tree, mk, &cx) {
                MenuAction::Chosen(path) => {
                    self.close();
                    return chosen(open, path);
                }
                MenuAction::Redraw => return Action::Redraw,
                MenuAction::Close => {
                    self.open = None;
                    self.popup = None;
                    self.active = Some(open);
                    return Action::Redraw;
                }
                MenuAction::None => match key {
                    Key::Left | Key::Right => {
                        let next = if key == Key::Left {
                            (open + n - 1) % n
                        } else {
                            (open + 1) % n
                        };
                        self.open_title(next, lay, text, m, px, true);
                        return Action::Redraw;
                    }
                    _ => return Action::Redraw,
                },
            }
        }
        match key {
            Key::Activate => {
                if self.is_active() {
                    self.close();
                } else {
                    self.active = Some(0);
                    self.underline = true;
                }
                Action::Redraw
            }
            Key::Char(c, alt) => {
                let c = c.to_lowercase().next().unwrap_or(c);
                if alt || self.active.is_some() {
                    if let Some(i) = self.titles.iter().position(|t| t.access_key() == Some(c)) {
                        self.underline = true;
                        self.open_title(i, lay, text, m, px, true);
                        return Action::Redraw;
                    }
                    return if self.is_active() {
                        Action::Redraw
                    } else {
                        Action::Ignored
                    };
                }
                Action::Ignored
            }
            _ if !self.is_active() => Action::Ignored,
            Key::Escape => {
                self.close();
                Action::Redraw
            }
            Key::Left | Key::Right => {
                let cur = self.active.unwrap_or(0);
                self.active = Some(if key == Key::Left {
                    (cur + n - 1) % n
                } else {
                    (cur + 1) % n
                });
                Action::Redraw
            }
            Key::Down | Key::Up | Key::Enter => {
                if let Some(i) = self.active {
                    self.open_title(i, lay, text, m, px, true);
                }
                Action::Redraw
            }
            Key::Home | Key::End => Action::Redraw,
        }
    }

    pub fn press(
        &mut self,
        x: i32,
        y: i32,
        lay: &Layout,
        text: &TextRenderer,
        m: &crate::theme::Theme,
        px: u32,
    ) -> Action {
        use crate::controls::menu::MenuAction;
        self.pointer = Some((x, y));
        if let (Some(open), true) = (
            self.open,
            self.popup.as_ref().is_some_and(|p| p.contains(x, y)),
        ) {
            let cx = Bar::ctx(lay, text, m, px);
            let tree = &self.menus[open];
            let popup = self.popup.as_mut().expect("checked above");
            return match popup.click(tree, x, y, &cx) {
                MenuAction::Chosen(path) => {
                    self.close();
                    chosen(open, path)
                }
                _ => Action::Redraw,
            };
        }
        if let Some(i) = lay.hit(x, y) {
            if self.open == Some(i) {
                self.close();
            } else {
                self.open_title(i, lay, text, m, px, false);
            }
            return Action::Redraw;
        }
        if self.open.is_some() {
            self.close();
            return Action::Redraw;
        }
        if self.active.is_some() {
            self.close();
            return Action::Passed;
        }
        Action::Ignored
    }

    pub fn motion(
        &mut self,
        x: i32,
        y: i32,
        lay: &Layout,
        text: &TextRenderer,
        m: &crate::theme::Theme,
        px: u32,
    ) -> Action {
        let moved = self.pointer.replace((x, y)).is_some_and(|p| p != (x, y));
        let Some(open) = self.open else {
            return Action::Ignored;
        };
        if self.popup.as_ref().is_some_and(|p| p.contains(x, y)) {
            let cx = Bar::ctx(lay, text, m, px);
            let tree = &self.menus[open];
            let popup = self.popup.as_mut().expect("checked above");
            popup.motion(tree, x, y, &cx);
            return Action::Redraw;
        }
        if moved
            && let Some(i) = lay.hit(x, y)
            && self.open != Some(i)
        {
            self.open_title(i, lay, text, m, px, false);
        }
        Action::Redraw
    }

    pub fn hover(&mut self, x: i32, y: i32, lay: &Layout) -> bool {
        self.pointer = Some((x, y));
        let hot = if self.open.is_some() {
            None
        } else {
            lay.hit(x, y)
        };
        std::mem::replace(&mut self.hot, hot) != hot
    }

    pub fn leave(&mut self) -> bool {
        self.hot.take().is_some()
    }

    pub fn draw(
        &self,
        c: &mut Canvas,
        text: &TextRenderer,
        theme: &crate::theme::Theme,
        lay: &Layout,
    ) {
        self.draw_titles(c, text, theme, lay);
        self.draw_popup(c, text, theme);
    }

    /// The bar's titles alone, without the open menu ([`Bar::draw_popup`]).
    pub fn draw_titles(
        &self,
        c: &mut Canvas,
        text: &TextRenderer,
        theme: &crate::theme::Theme,
        lay: &Layout,
    ) {
        self.draw_titles_on(c, text, theme, lay, None);
    }

    /// [`Bar::draw_titles`] over clear glass: no strip, and titles at rest in the caption
    /// title's ink ([`crate::look::ink_on_glass`]), which reads over the glass where the
    /// scheme's menu ink may not.
    pub fn draw_titles_on_glass(
        &self,
        c: &mut Canvas,
        text: &TextRenderer,
        theme: &crate::theme::Theme,
        lay: &Layout,
    ) {
        let ink = crate::look::ink_on_glass(theme);
        self.draw_titles_on(c, text, theme, lay, ink);
    }

    fn draw_titles_on(
        &self,
        c: &mut Canvas,
        text: &TextRenderer,
        theme: &crate::theme::Theme,
        lay: &Layout,
        glass: Option<Color>,
    ) {
        let px = theme.fonts.size_px;
        let p = &theme.paint();
        let shown = self.open.or(self.active);
        draw_on(
            c,
            text,
            p,
            lay,
            &self.titles,
            shown,
            self.hot,
            self.underlined(theme),
            self.banded,
            glass,
            px,
        );
    }

    /// The open menu, if any.
    pub fn draw_popup(&self, c: &mut Canvas, text: &TextRenderer, theme: &crate::theme::Theme) {
        if let Some(popup) = &self.popup {
            popup.draw(c, theme, text, self.underlined(theme));
        }
    }

    /// Whether access keys show: while Alt or F10 holds the bar, or while the window's
    /// cues show them ([`crate::theme::Theme::access_keys`]).
    fn underlined(&self, theme: &crate::theme::Theme) -> bool {
        self.underline || theme.access_keys
    }
}

/// The open title's menu; dismissing it closes the bar.
impl Hosted for Bar {
    fn spots(&self) -> Vec<Spot> {
        self.popup
            .as_ref()
            .map(crate::controls::menu::PopupMenu::spots)
            .unwrap_or_default()
    }
    fn place(&mut self, level: usize, origin: (i32, i32)) {
        if let Some(p) = self.popup.as_mut() {
            p.place(level, origin);
        }
    }
    fn shadow(&self, theme: &crate::theme::Theme) -> i32 {
        crate::controls::menu::level_shadow(theme)
    }
    fn draw_level(
        &self,
        level: usize,
        c: &mut Canvas,
        by: (i32, i32),
        theme: &crate::theme::Theme,
        text: &TextRenderer,
    ) {
        if let Some(p) = &self.popup {
            p.draw_level(level, by, c, theme, text, self.underlined(theme));
        }
    }
    fn host(&mut self) {
        self.hosted = true;
        if let Some(p) = self.popup.as_mut() {
            p.host();
        }
    }
    fn dismiss(&mut self) {
        self.close();
    }
    fn due(&self) -> Option<std::time::Instant> {
        self.popup.as_ref().and_then(|p| p.due())
    }
    fn settle(&mut self, now: std::time::Instant) -> bool {
        self.popup.as_mut().is_some_and(|p| p.settle(now))
    }
    fn wheel(&mut self, x: i32, y: i32, rows: i32) -> bool {
        self.popup.as_mut().is_some_and(|p| p.wheel(x, y, rows))
    }
}

impl Bar {
    pub fn access(&self, lay: &Layout, tree: &mut Tree, parent: NodeId) -> Option<NodeId> {
        let bar = tree.push(parent, "menubar", access::node(Role::MenuBar, lay.bar));
        let mut focus = None;
        for (i, (t, r)) in self.titles.iter().zip(&lay.frames).enumerate() {
            let mut n = access::node(Role::MenuItem, *r);
            n.set_label(t.label.as_str());
            n.set_has_popup(accesskit::HasPopup::Menu);
            n.set_expanded(self.open == Some(i));
            access::focusable(&mut n, true);
            let id = tree.push(bar, i, n);
            if self.open == Some(i)
                && let Some(p) = &self.popup
            {
                focus = Some(p.access(tree, id, "menu"));
            } else if self.active == Some(i) && self.open.is_none() {
                focus = Some(id);
            }
        }
        focus
    }
}

#[cfg(test)]
mod bar_tests {
    use super::*;
    use crate::controls::menu::{MenuItem, MenuTree};
    use crate::theme::{FontConfig, Theme};

    fn bar() -> Bar {
        Bar::new(vec![
            (
                "&File",
                vec![
                    MenuItem::item("&New"),
                    MenuItem::Separator,
                    MenuItem::item("E&xit"),
                ],
            ),
            ("&Edit", vec![MenuItem::item("&Undo")]),
        ])
    }

    fn nested_bar() -> Bar {
        let new = MenuTree::flat(vec![
            MenuItem::item("&Folder"),
            MenuItem::item("&Text Document"),
        ]);
        let mut file = MenuTree::new();
        file.push_sub(MenuItem::item("Ne&w"), new);
        file.push(MenuItem::Separator);
        file.push(MenuItem::item("E&xit"));
        Bar::with_trees(vec![
            ("&File", file),
            ("&Edit", MenuTree::flat(vec![MenuItem::item("&Undo")])),
        ])
    }

    #[test]
    fn opens_says_whether_a_key_opens_a_menu_as_key_does() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let px = theme.fonts.size_px;
        let b = bar();
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 40),
            &b.titles,
            &MenuTitles::CLASSIC,
        );
        let mut armed = bar();
        armed.key(Key::Activate, &lay, &text, &theme, px);
        let keys = [
            Key::Char('f', true),
            Key::Char('E', true),
            Key::Char('q', true),
            Key::Char('f', false),
            Key::Down,
            Key::Enter,
            Key::Left,
            Key::Escape,
            Key::Activate,
        ];
        for start in [&b, &armed] {
            for key in keys {
                let mut after = start.clone();
                after.key(key, &lay, &text, &theme, px);
                assert_eq!(
                    start.opens(key),
                    after.open.is_some(),
                    "{key:?} from active {:?}",
                    start.active
                );
            }
        }
    }

    #[test]
    fn a_hosted_bar_hangs_each_menu_under_its_title_and_draws_only_the_titles() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let px = theme.fonts.size_px;
        let mut b = bar();
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 40),
            &b.titles,
            &MenuTitles::CLASSIC,
        );
        let drawn = |b: &Bar| {
            let mut c = Canvas::new(300, 200);
            b.draw(&mut c, &text, &theme, &lay);
            c.pixels
        };
        let titles = drawn(&b);
        b.open_title(0, &lay, &text, &theme, px, false);
        assert_ne!(drawn(&b), titles, "an open menu draws in the window");
        b.host();
        let spots = b.spots();
        assert_eq!(spots.len(), 1);
        assert_eq!(spots[0].anchor, Anchor::Below(lay.frames[0]));
        b.open_title(1, &lay, &text, &theme, px, false);
        assert_eq!(b.spots()[0].anchor, Anchor::Below(lay.frames[1]));
        assert_eq!(
            drawn(&b),
            {
                let mut c = Canvas::new(300, 200);
                b.draw_titles(&mut c, &text, &theme, &lay);
                c.pixels
            },
            "a later title's menu is left out too"
        );
        b.place(0, (500, -90));
        assert_eq!((b.spots()[0].rect.x, b.spots()[0].rect.y), (500, -90));
        b.dismiss();
        assert!(!b.is_active() && b.spots().is_empty());
    }

    #[test]
    fn a_hosted_bar_menu_too_tall_for_its_room_scrolls_by_the_wheel() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let px = theme.fonts.size_px;
        let rows: Vec<_> = (1..=30)
            .map(|i| MenuItem::item(&format!("Test Program Number {i:02} With A Long Name")))
            .collect();
        let mut b = Bar::new(vec![("&File", rows)]);
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 40),
            &b.titles,
            &MenuTitles::CLASSIC,
        )
        .reaching(Rect::new(0, 0, 300, 200));
        b.open_title(0, &lay, &text, &theme, px, false);
        b.host();
        let first = |b: &Bar| {
            b.popup.as_ref().unwrap().levels()[0]
                .layout
                .scroll
                .map(|s| s.first)
        };
        assert_eq!(first(&b), Some(0));
        let r = b.spots()[0].rect;
        let (x, y) = (r.x + 20, r.y + r.height / 2);
        assert!(!b.wheel(x, y, -3), "the first row is already at the top");
        assert!(b.wheel(x, y, 3));
        assert_eq!(first(&b), Some(3));
        assert!(
            !b.wheel(r.right() + 20, y, 3),
            "off the menu nothing scrolls"
        );
        let mut none: Option<crate::controls::menu::PopupMenu> = None;
        assert!(!none.wheel(x, y, 3));
    }

    #[test]
    fn a_bar_reaching_past_its_width_fits_menus_to_their_rows() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let px = theme.fonts.size_px;
        let mut b = Bar::new(vec![(
            "&File",
            vec![MenuItem::item(
                "&Open the most recently saved document again",
            )],
        )]);
        let titles = b.titles.clone();
        let width = |b: &mut Bar, lay: &Layout| {
            b.open_title(0, lay, &text, &theme, px, false);
            b.popup.as_ref().expect("open").rect().width
        };
        let at = |w| {
            Layout::compute(
                &text,
                px,
                Rect::new(0, 0, w, 40),
                &titles,
                &MenuTitles::CLASSIC,
            )
        };
        let natural = width(&mut b, &at(1920));
        assert!(natural > 120, "the row needs {natural} px");
        assert_eq!(
            width(&mut b, &at(120)),
            120,
            "a menu under a narrow bar fits it"
        );
        let reaching = at(120).reaching(Rect::new(0, 0, 1920, 1080));
        assert_eq!(
            width(&mut b, &reaching),
            natural,
            "a reaching bar's menu keeps its rows whole"
        );
    }

    #[test]
    fn keyboard_walks_titles_and_picks_rows() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let (m, px) = (&theme, theme.fonts.size_px);
        let mut b = bar();
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 200),
            &b.titles,
            &MenuTitles::CLASSIC,
        );
        assert_eq!(b.key(Key::Down, &lay, &text, m, px), Action::Ignored);
        assert_eq!(b.key(Key::Activate, &lay, &text, m, px), Action::Redraw);
        assert!(b.underline && b.active == Some(0) && b.open.is_none());
        b.key(Key::Right, &lay, &text, m, px);
        assert_eq!(b.active, Some(1));
        b.key(Key::Down, &lay, &text, m, px);
        assert_eq!((b.open, b.hovered()), (Some(1), Some(0)));
        b.key(Key::Left, &lay, &text, m, px);
        assert_eq!((b.open, b.hovered()), (Some(0), Some(0)));
        b.key(Key::Down, &lay, &text, m, px);
        assert_eq!(b.hovered(), Some(2), "skips the separator");
        assert_eq!(
            b.key(Key::Enter, &lay, &text, m, px),
            Action::Chosen {
                title: 0,
                row: 2,
                path: vec![2]
            }
        );
        assert!(!b.is_active());
        assert_eq!(
            b.key(Key::Char('e', true), &lay, &text, m, px),
            Action::Redraw
        );
        assert_eq!(b.open, Some(1));
        assert_eq!(
            b.key(Key::Char('U', false), &lay, &text, m, px),
            Action::Chosen {
                title: 1,
                row: 0,
                path: vec![0]
            }
        );
        b.key(Key::Char('f', true), &lay, &text, m, px);
        b.key(Key::Escape, &lay, &text, m, px);
        assert_eq!((b.open, b.active), (None, Some(0)));
        b.key(Key::Escape, &lay, &text, m, px);
        assert!(!b.is_active());
    }

    #[test]
    fn a_nested_row_reports_its_whole_path() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let (m, px) = (&theme, theme.fonts.size_px);
        let mut b = nested_bar();
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 200),
            &b.titles,
            &MenuTitles::CLASSIC,
        );
        b.key(Key::Char('f', true), &lay, &text, m, px);
        assert_eq!(b.hovered(), Some(0));
        assert_eq!(b.key(Key::Right, &lay, &text, m, px), Action::Redraw);
        assert_eq!(b.hovered(), Some(0), "the child's first row");
        b.key(Key::Down, &lay, &text, m, px);
        assert_eq!(
            b.key(Key::Enter, &lay, &text, m, px),
            Action::Chosen {
                title: 0,
                row: 0,
                path: vec![0, 1]
            }
        );
        b.key(Key::Char('f', true), &lay, &text, m, px);
        b.key(Key::Right, &lay, &text, m, px);
        b.key(Key::Escape, &lay, &text, m, px);
        assert_eq!(b.open, Some(0));
        assert_eq!(b.hovered(), Some(0));
        b.key(Key::Escape, &lay, &text, m, px);
        assert_eq!((b.open, b.active), (None, Some(0)));
        b.key(Key::Char('f', true), &lay, &text, m, px);
        b.key(Key::Down, &lay, &text, m, px);
        assert_eq!(b.hovered(), Some(2), "Exit");
        b.key(Key::Right, &lay, &text, m, px);
        assert_eq!(b.open, Some(1));
    }

    #[test]
    fn a_menu_underlines_its_keys_only_when_the_keyboard_opened_it() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let (m, px) = (&theme, theme.fonts.size_px);
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 200),
            &bar().titles,
            &MenuTitles::CLASSIC,
        );
        // The bar's open menu as drawn, and the same popup drawn with the underlines.
        let drawn = |b: &Bar| {
            let mut c = Canvas::new(300, 200);
            b.draw_popup(&mut c, &text, &theme);
            let mut keys = Canvas::new(300, 200);
            b.popup
                .as_ref()
                .unwrap()
                .draw(&mut keys, &theme, &text, true);
            (c.pixels, keys.pixels)
        };
        let mut by_pointer = bar();
        let f = lay.frames[0];
        by_pointer.press(f.x + 3, f.y + 3, &lay, &text, m, px);
        let (shown, keys) = drawn(&by_pointer);
        assert!(shown != keys, "opened with the pointer: no underlines");
        by_pointer.key(Key::Right, &lay, &text, m, px);
        assert_eq!(by_pointer.open, Some(1));
        let (shown, keys) = drawn(&by_pointer);
        assert!(shown != keys, "arrowed on from the pointer: still none");
        let mut by_key = bar();
        by_key.key(Key::Char('f', true), &lay, &text, m, px);
        assert_eq!(by_key.open, Some(0));
        let (shown, keys) = drawn(&by_key);
        assert!(shown == keys, "opened with Alt+F: underlined");
    }

    #[test]
    fn a_default_theme_draws_bar_titles_and_form_labels_without_underlines() {
        use crate::controls::form::{self, Form, Item};
        use crate::interface::Interface;
        let text = TextRenderer::load(&FontConfig::default());
        let themes = [
            Theme::default(),
            crate::interfaces::theme_for(Interface::Classic),
            crate::interfaces::theme_for(Interface::Blue),
            crate::interfaces::theme_for(Interface::Glass),
        ];
        for theme in themes {
            let px = theme.fonts.size_px;
            let titles = |t: &Theme, file: &str| {
                let b = Bar::new(vec![(file, vec![])]);
                let lay = Layout::compute(
                    &text,
                    px,
                    Rect::new(0, 0, 120, 20),
                    &b.titles,
                    &MenuTitles::CLASSIC,
                );
                let mut c = Canvas::new(120, 20);
                b.draw_titles(&mut c, &text, t, &lay);
                c.pixels
            };
            let label = |t: &Theme, name: &str| {
                let f = Form::new(vec![Item::label("l", Rect::new(4, 4, 80, 13), name)]);
                let mut c = Canvas::new(90, 22);
                c.fill_rect(c.bounds(), t.colors.button_face);
                form::draw(&mut c, &text, &t.paint(), &f, false, 11);
                c.pixels
            };
            let cued = Theme {
                access_keys: true,
                ..theme.clone()
            };
            assert!(
                titles(&theme, "&File") == titles(&theme, "File"),
                "the title draws as one without a key"
            );
            assert!(
                label(&theme, "&Name:") == label(&theme, "Name:"),
                "the label draws as one without a key"
            );
            assert!(
                titles(&cued, "&File") != titles(&cued, "File"),
                "cued: underlined"
            );
            assert!(
                label(&cued, "&Name:") != label(&cued, "Name:"),
                "cued: underlined"
            );
        }
    }

    #[test]
    fn the_titles_underline_while_the_window_shows_its_cues() {
        let text = TextRenderer::load(&FontConfig::default());
        let hidden = Theme::default();
        let cued = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let px = cued.fonts.size_px;
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 20),
            &bar().titles,
            &MenuTitles::CLASSIC,
        );
        let drawn = |b: &Bar, theme: &Theme| {
            let mut c = Canvas::new(300, 20);
            b.draw_titles(&mut c, &text, theme, &lay);
            c.pixels
        };
        let mut b = bar();
        let (plain, keys) = (drawn(&b, &hidden), drawn(&b, &cued));
        assert!(plain != keys, "cues shown: the titles underline at rest");
        b.key(Key::Activate, &lay, &text, &hidden, px);
        assert!(
            drawn(&b, &hidden) == drawn(&b, &cued),
            "Alt holds the bar: underlined with the cues hidden too"
        );
        b.key(Key::Escape, &lay, &text, &hidden, px);
        assert!(drawn(&b, &hidden) == plain, "Esc with cues hidden: none");
        assert!(
            drawn(&b, &cued) == keys,
            "Esc with cues shown: still underlined"
        );
    }

    #[test]
    fn pointer_opens_hovers_and_chooses() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let (m, px) = (&theme, theme.fonts.size_px);
        let mut b = bar();
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 200),
            &b.titles,
            &MenuTitles::CLASSIC,
        );
        let f = lay.frames[0];
        assert_eq!(
            b.press(f.x + 3, f.y + 3, &lay, &text, m, px),
            Action::Redraw
        );
        assert_eq!(b.open, Some(0));
        let popup = b.popup.clone().unwrap();
        let (px0, py0) = popup.levels()[0].origin;
        assert_eq!((px0, py0), lay.popup_origin(0));
        let exit_row = popup.levels()[0].layout.rows[2];
        b.motion(
            px0 + exit_row.x + 5,
            py0 + exit_row.y + 5,
            &lay,
            &text,
            m,
            px,
        );
        assert_eq!(b.hovered(), Some(2));
        assert_eq!(
            b.press(
                px0 + exit_row.x + 5,
                py0 + exit_row.y + 5,
                &lay,
                &text,
                m,
                px
            ),
            Action::Chosen {
                title: 0,
                row: 2,
                path: vec![2]
            }
        );
        b.press(f.x + 3, f.y + 3, &lay, &text, m, px);
        b.press(f.x + 3, f.y + 3, &lay, &text, m, px);
        assert!(b.open.is_none());
        assert_eq!(b.press(150, 150, &lay, &text, m, px), Action::Ignored);
        let mut c = Canvas::new(300, 200);
        b.press(f.x + 3, f.y + 3, &lay, &text, m, px);
        b.draw(&mut c, &text, &theme, &lay);
        assert_eq!(
            c.get(px0 + 1, py0 + 1),
            theme.colors.button_hilight.argb(),
            "popup edge"
        );
    }

    #[test]
    fn a_press_off_the_bar_in_keyboard_mode_ends_it_and_passes_on() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let (m, px) = (&theme, theme.fonts.size_px);
        let mut b = bar();
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 200),
            &b.titles,
            &MenuTitles::CLASSIC,
        );
        b.key(Key::Char('e', true), &lay, &text, m, px);
        b.key(Key::Escape, &lay, &text, m, px);
        assert_eq!(b.active, Some(1), "Esc leaves Edit lit");
        assert_eq!(b.press(150, 150, &lay, &text, m, px), Action::Passed);
        assert!(!b.is_active());
        assert_eq!(b.press(150, 150, &lay, &text, m, px), Action::Ignored);

        b.key(Key::Char('f', true), &lay, &text, m, px);
        assert_eq!(
            b.press(150, 150, &lay, &text, m, px),
            Action::Redraw,
            "a press off an open menu only closes it"
        );
        assert!(!b.is_active());
    }

    #[test]
    fn a_motion_that_leaves_the_pointer_still_keeps_the_title_the_keyboard_picked() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let (m, px) = (&theme, theme.fonts.size_px);
        let mut b = bar();
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 200),
            &b.titles,
            &MenuTitles::CLASSIC,
        );
        let (f, e) = (lay.frames[0], lay.frames[1]);
        b.press(f.x + 3, f.y + 3, &lay, &text, m, px);
        b.motion(e.x + 3, e.y + 3, &lay, &text, m, px);
        assert_eq!(b.open, Some(1), "a move onto a title opens it");
        b.key(Key::Left, &lay, &text, m, px);
        b.motion(e.x + 3, e.y + 3, &lay, &text, m, px);
        assert_eq!(b.open, Some(0), "the pointer resting on Edit");
        b.motion(e.x + 4, e.y + 3, &lay, &text, m, px);
        assert_eq!(b.open, Some(1), "a move within Edit");

        b.close();
        b.hover(e.x + 4, e.y + 3, &lay);
        b.key(Key::Char('f', true), &lay, &text, m, px);
        b.motion(e.x + 4, e.y + 3, &lay, &text, m, px);
        assert_eq!(
            b.open,
            Some(0),
            "File opened from the keyboard over a still Edit"
        );
    }

    #[test]
    fn hovering_a_nested_row_opens_its_child() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let (m, px) = (&theme, theme.fonts.size_px);
        let mut b = nested_bar();
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 200),
            &b.titles,
            &MenuTitles::CLASSIC,
        );
        let f = lay.frames[0];
        b.press(f.x + 3, f.y + 3, &lay, &text, m, px);
        let popup = b.popup.clone().unwrap();
        let (ox, oy) = popup.levels()[0].origin;
        let new_row = popup.levels()[0].layout.rows[0];
        b.motion(
            ox + new_row.x + 5,
            oy + new_row.y + new_row.height / 2,
            &lay,
            &text,
            m,
            px,
        );
        let due = b.due().expect("the submenu waits out the hover delay");
        assert!(b.settle(due));
        let popup = b.popup.clone().unwrap();
        assert_eq!(popup.depth(), 2);
        let child = &popup.levels()[1];
        let row = child.layout.rows[0];
        assert_eq!(
            b.press(
                child.origin.0 + row.x + 5,
                child.origin.1 + row.y + 5,
                &lay,
                &text,
                m,
                px
            ),
            Action::Chosen {
                title: 0,
                row: 0,
                path: vec![0, 0]
            }
        );
    }

    #[test]
    fn the_open_menus_row_has_the_focus() {
        use crate::access::{ROOT, Tree, accesskit::Role};
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let (m, px) = (&theme, theme.fonts.size_px);
        let mut b = nested_bar();
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 200),
            &b.titles,
            &MenuTitles::CLASSIC,
        );
        let mut tree = Tree::window("T", (300, 200));
        assert_eq!(b.access(&lay, &mut tree, ROOT), None);

        b.key(Key::Activate, &lay, &text, m, px);
        b.key(Key::Down, &lay, &text, m, px);
        b.key(Key::Right, &lay, &text, m, px);
        let mut tree = Tree::window("T", (300, 200));
        let focus = b
            .access(&lay, &mut tree, ROOT)
            .expect("the menus hold the focus");
        let row = tree.get(focus).unwrap();
        assert_eq!((row.role(), row.label()), (Role::MenuItem, Some("Folder")));
        let new = tree.find(Role::Menu, "New").expect("the New row is a menu");
        assert_eq!(tree.get(new).unwrap().is_expanded(), Some(true));
        assert!(
            tree.get(new).unwrap().children().contains(&focus),
            "the submenu's rows hang under its row"
        );
        let file = tree.find(Role::MenuItem, "File").expect("the File title");
        assert_eq!(tree.get(file).unwrap().is_expanded(), Some(true));
        let menu = tree.get(file).unwrap().children()[0];
        assert_eq!(
            (
                tree.get(menu).unwrap().role(),
                tree.get(menu).unwrap().label()
            ),
            (Role::Menu, Some("File")),
            "the drop-down is named by its title"
        );
    }

    #[test]
    fn the_title_under_the_pointer_is_hot_until_a_menu_opens() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let px = theme.fonts.size_px;
        let mut b = bar();
        let lay = Layout::compute(
            &text,
            px,
            Rect::new(0, 0, 300, 200),
            &b.titles,
            &MenuTitles::CLASSIC,
        );
        let (f, e) = (lay.frames[0], lay.frames[1]);
        assert!(b.hover(f.x + 2, f.y + 2, &lay));
        assert_eq!(b.hot, Some(0));
        assert!(!b.hover(f.x + 3, f.y + 2, &lay), "same title: no change");
        assert!(b.hover(e.x + 2, e.y + 2, &lay));
        assert_eq!(b.hot, Some(1));
        assert!(b.hover(5, 100, &lay));
        assert_eq!(b.hot, None);
        b.hover(f.x + 2, f.y + 2, &lay);
        assert!(b.leave());
        assert!(!b.leave());
        b.hover(f.x + 2, f.y + 2, &lay);
        b.open_title(0, &lay, &text, &theme, px, false);
        assert_eq!(b.hot, None, "an open menu leaves no title hot");
        assert!(
            !b.hover(e.x + 2, e.y + 2, &lay),
            "nor does hovering while it is down"
        );
    }

    #[test]
    fn under_glass_a_bar_across_the_top_draws_its_band_and_reports_no_glass() {
        use crate::interface::Interface;
        use crate::interfaces::theme_for;
        let text = TextRenderer::load(&FontConfig::default());
        let b = bar();
        let theme = theme_for(Interface::Glass);
        let lay = b.layout(
            &text,
            theme.fonts.size_px,
            Rect::new(0, 0, 200, 60),
            &theme.controls(),
        );
        let mut c = Canvas::new(200, 60);
        c.fill_rect(c.bounds(), crate::theme::Color::rgb(1, 2, 3));
        b.draw(&mut c, &text, &theme, &lay);
        assert_eq!(
            c.take_glass_top(),
            0,
            "the frame's glass ends above the bar"
        );
        let past = c.get(190, lay.bar.y + 2);
        assert_eq!(past >> 24, 0xFF, "the band is opaque past the titles");
        assert_ne!(past, 0xFF01_0203, "and covers the client");
        let f = lay.frames[0];
        let ink = theme.colors.menu_text.argb();
        let inked = (f.x..f.right()).any(|x| (f.y..f.bottom()).any(|y| c.get(x, y) == ink));
        assert!(inked, "the first title is inked {ink:08X}");
    }

    /// Title `i`'s device pixels, drawn under Glass at scale `s`.
    fn glass_title(b: &Bar, i: usize, s: i32) -> Vec<u32> {
        let text = TextRenderer::load(&FontConfig::default());
        let base = crate::interfaces::theme_for(crate::interface::Interface::Glass);
        let theme = Theme {
            look: base.look.at_scale(s),
            ..base
        };
        let lay = b.layout(
            &text,
            theme.fonts.size_px,
            Rect::new(0, 0, 200, 40),
            &theme.controls(),
        );
        let mut c = Canvas::with_scale(200, 40, s);
        b.draw_titles(&mut c, &text, &theme, &lay);
        let f = lay.frames[i].scaled(s);
        let dw = c.device_size().0 as i32;
        let px = &c.pixels;
        (f.y..f.bottom())
            .flat_map(|y| (f.x..f.right()).map(move |x| px[(y * dw + x) as usize]))
            .collect()
    }

    #[test]
    fn under_glass_high_contrast_a_lit_or_open_title_is_the_highlight_under_its_text() {
        use crate::glass::contrast::Contrast;
        use crate::glass::{Settings, Style};
        use crate::interface::Interface;
        let text = TextRenderer::load(&FontConfig::default());
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let settings = Settings {
                    style: look,
                    contrast: Some(c),
                    ..Settings::default()
                };
                let theme = crate::interfaces::theme_with(
                    Interface::Glass,
                    crate::blue::Variant::default(),
                    false,
                    &settings,
                );
                let cs = &theme.colors;
                let lay = b_layout(&text, &theme);
                for (what, lit) in [
                    ("hovered", (|b: &mut Bar| b.hot = Some(1)) as fn(&mut Bar)),
                    ("keyboard", |b| b.active = Some(1)),
                    ("open", |b| b.open = Some(1)),
                ] {
                    let mut b = bar();
                    lit(&mut b);
                    let mut canvas = Canvas::new(200, 40);
                    b.draw_titles(&mut canvas, &text, &theme, &lay);
                    let f = lay.frames[1];
                    let px: Vec<u32> = (f.y..f.bottom())
                        .flat_map(|y| (f.x..f.right()).map(move |x| (x, y)))
                        .map(|(x, y)| canvas.get(x, y))
                        .collect();
                    let what = format!("{look:?} {} {what}", c.name());
                    let ground = px.iter().filter(|&&p| p == cs.hilight.argb()).count();
                    assert!(
                        ground * 2 > px.len(),
                        "{what}: the title is the highlight, {ground} of {} px",
                        px.len()
                    );
                    let ink = cs.hilight_text.argb();
                    assert!(px.contains(&ink), "{what}: its text is {ink:08X}");
                }
            }
        }
    }

    fn b_layout(text: &TextRenderer, theme: &Theme) -> Layout {
        bar().layout(
            text,
            theme.fonts.size_px,
            Rect::new(0, 0, 200, 40),
            &theme.controls(),
        )
    }

    #[test]
    fn under_glass_one_title_lights_at_a_time() {
        for s in [1, 2] {
            let mut b = bar();
            let rest = glass_title(&b, 1, s);
            b.hot = Some(1);
            assert_ne!(
                glass_title(&b, 1, s),
                rest,
                "at {s}: a hovered title lights"
            );
            b.active = Some(0);
            assert_eq!(
                glass_title(&b, 1, s),
                rest,
                "at {s}: not while the keyboard has File lit"
            );
        }
    }

    /// Over glass, a title at rest is inked in the caption title's ink, focused or not, at
    /// scale 1 and 2: black on light glass, white (DEDFDF unfocused) on dark glass, never the
    /// scheme's grey.
    #[test]
    fn titles_over_glass_take_the_caption_ink_focused_or_not() {
        use crate::glass::{Material, Mode, Settings, caption_ink};
        use crate::interface::Interface;
        let text = TextRenderer::load(&FontConfig::default());
        let b = bar();
        for (material, mode) in [
            (Material::Frosted, Mode::Light),
            (Material::Smoked, Mode::Light),
            (Material::Smoked, Mode::Dark),
        ] {
            let settings = Settings {
                material,
                mode,
                ..Settings::default()
            };
            let base = crate::interfaces::theme_with(
                Interface::Glass,
                crate::blue::Variant::default(),
                false,
                &settings,
            );
            let ([focused, unfocused], _) = caption_ink(material, mode);
            for s in [1, 2] {
                for (active, ink) in [(true, focused), (false, unfocused)] {
                    let theme = Theme {
                        active,
                        look: base.look.at_scale(s),
                        ..base.clone()
                    };
                    let client = Rect::new(0, 0, 200, 40);
                    let lay = b.layout(&text, theme.fonts.size_px, client, &theme.controls());
                    let mut c = Canvas::with_scale(200, 40, s);
                    b.draw_titles_on_glass(&mut c, &text, &theme, &lay);
                    let f = lay.frames[0].scaled(s);
                    let dw = c.device_size().0 as i32;
                    let px: Vec<u32> = (f.y..f.bottom())
                        .flat_map(|y| (f.x..f.right()).map(move |x| (y * dw + x) as usize))
                        .map(|i| c.pixels[i])
                        .collect();
                    let what = format!("{material:?} {mode:?} at {s}, active {active}");
                    assert!(px.contains(&ink.argb()), "{what}: inked {:08X}", ink.argb());
                    let grey = theme.colors.gray_text.argb();
                    assert!(!px.contains(&grey), "{what}: no {grey:08X}");
                }
            }
        }
    }
}
