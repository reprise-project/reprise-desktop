//! The pointer goes over every row, cell, gap, title, bar and edge of the list controls: the
//! rects they name for it, drawn alone over the last frame, give the frame drawn whole. So does any
//! other part.

use std::collections::HashMap;

use crate::blue::Variant;
use crate::controls::{listview, shellview};
use crate::glass::{self, Settings};
use crate::interface::Interface;
use crate::interfaces::theme_with;
use crate::look::widgets::item;
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::textedit::TextEdit;
use crate::theme::Theme;

const SIZE: (u32, u32) = (330, 230);
const VIEW: Rect = Rect::new(10, 8, 306, 212);

trait Lit {
    type Lights: Copy + PartialEq + std::fmt::Debug;
    fn lights(&self) -> Self::Lights;
    fn point(&mut self, theme: &Theme, text: &TextRenderer, x: i32, y: i32);
    fn relit(&self, theme: &Theme, was: Self::Lights) -> Vec<Rect>;
    fn draw(&self, c: &mut Canvas, theme: &Theme, text: &TextRenderer);
}

impl<R: listview::Rows> Lit for listview::ListView<R> {
    type Lights = listview::Lights;

    fn lights(&self) -> listview::Lights {
        self.lights()
    }

    fn point(&mut self, theme: &Theme, text: &TextRenderer, x: i32, y: i32) {
        let lay = listview::layout(self, VIEW, &theme.controls());
        let hit = self.hit(&lay, x, y);
        self.bars.motion(hit.bar());
        self.header.motion(hit.column());
        if item::boxed(&theme.paint()) {
            self.hover(&lay, x, y);
        }
        self.rest_at(&lay, x, y, text, theme.fonts.size_px);
    }

    fn relit(&self, theme: &Theme, was: listview::Lights) -> Vec<Rect> {
        let lay = listview::layout(self, VIEW, &theme.controls());
        self.relit(&lay, was)
    }

    fn draw(&self, c: &mut Canvas, theme: &Theme, text: &TextRenderer) {
        let lay = listview::layout(self, VIEW, &theme.controls());
        let (p, px) = (theme.paint(), theme.fonts.size_px);
        listview::draw(c, text, &p, self, &lay, self.bars.lit(), px);
    }
}

impl Lit for shellview::ShellView {
    type Lights = shellview::Lights;

    fn lights(&self) -> shellview::Lights {
        self.lights()
    }

    fn point(&mut self, theme: &Theme, text: &TextRenderer, x: i32, y: i32) {
        let lay = shellview::layout(self, VIEW, &theme.controls());
        let hit = shellview::cell_hit(self, &lay, x, y);
        self.bars.motion(hit.bar());
        self.header.motion(match hit {
            shellview::Hit::Header(i) => Some(i),
            _ => None,
        });
        if item::boxed(&theme.paint()) {
            self.hover(&lay, x, y, text, theme.fonts.size_px);
        }
        let on = shellview::on_note_button(self, &lay, text, theme.fonts.size_px, x, y);
        if let Some(n) = &mut self.note {
            n.button.motion(on);
        }
    }

    fn relit(&self, theme: &Theme, was: shellview::Lights) -> Vec<Rect> {
        self.relit(&shellview::layout(self, VIEW, &theme.controls()), was)
    }

    fn draw(&self, c: &mut Canvas, theme: &Theme, text: &TextRenderer) {
        let lay = shellview::layout(self, VIEW, &theme.controls());
        let (p, px) = (theme.paint(), theme.fonts.size_px);
        shellview::draw(c, text, &p, self, &lay, self.bars.lit(), px);
    }
}

pub(crate) fn themes(look: Interface, settings: &Settings) -> Vec<(String, Theme)> {
    let mut out = Vec::new();
    for dark in [false, true] {
        for pct in [100, 200] {
            let theme = theme_with(look, Variant::Blue, dark, settings).with_text_size(pct);
            let name = format!("{look:?}, dark {dark}, text {pct}%");
            if look != Interface::Classic || !dark {
                out.push((name, theme));
            }
        }
    }
    out
}

fn sweep<L: Lit>(what: &str, control: &mut L, theme: &Theme, text: &TextRenderer) {
    for scale in [1, 2] {
        let ground = |c: &mut Canvas| c.fill_rect(c.bounds(), theme.colors.button_face);
        let mut wholes = HashMap::new();
        let mut whole = |control: &L| {
            let drawn = wholes.entry(format!("{:?}", control.lights()));
            let (c, tip) = drawn.or_insert_with(|| {
                let mut c = Canvas::with_scale(SIZE.0, SIZE.1, scale);
                ground(&mut c);
                control.draw(&mut c, theme, text);
                let tip = c.take_offer();
                (c, tip)
            });
            (c.clone(), tip.as_ref().map(|t| t.text.clone()))
        };
        control.point(theme, text, 0, 0);
        let (mut shown, _) = whole(control);
        let mut frames = 0;
        for x in (0..SIZE.0 as i32).step_by(19) {
            for y in (0..SIZE.1 as i32).step_by(3) {
                let was = control.lights();
                control.point(theme, text, x, y);
                if control.lights() == was {
                    continue;
                }
                let at = format!("{what} at scale {scale}, pointer at {x},{y}");
                let (want, tip) = whole(control);
                for r in control.relit(theme, was) {
                    let offered = shown.with_clip(r, |c| {
                        c.clear_rect(r);
                        ground(c);
                        control.draw(c, theme, text);
                        c.take_offer()
                    });
                    assert_eq!(offered.map(|t| t.text), tip, "{at}: the tip's text");
                }
                let off = shown.differing_rect(&want);
                assert!(off.is_empty(), "{at}: {off:?} shows the last frame");
                frames += 1;
            }
        }
        assert!(frames > 0 || !item::boxed(&theme.paint()), "{what}: nothing lit");
        let (mut want, _) = whole(control);
        let caret = want.take_caret();
        for x in (3..SIZE.0 as i32).step_by(61) {
            for y in (5..SIZE.1 as i32).step_by(47) {
                let r = Rect::new(x, y, 61, 47);
                let mut part = want.clone();
                part.with_clip(r, |c| {
                    c.clear_rect(r);
                    ground(c);
                    control.draw(c, theme, text);
                });
                let off = part.differing_rect(&want);
                assert!(off.is_empty(), "{what} at scale {scale}, {r:?} drawn alone: {off:?}");
                assert_eq!(part.take_caret(), caret, "{what} at scale {scale}, {r:?}: the caret");
            }
        }
    }
}

fn sweep_views(look: Interface, settings: &Settings) {
    use shellview::Mode;
    for (name, theme) in themes(look, settings) {
        let text = TextRenderer::load(&theme.fonts);
        for (mode, grouped) in [
            (Mode::Details, true),
            (Mode::List, false),
            (Mode::Icons, true),
            (Mode::Tiles, false),
            (Mode::Thumbnails, false),
        ] {
            let mut sv = shellview::sample(mode, grouped);
            // Marks above and below the letters run into the rows beside a name's own.
            sv.entries[1].name =
                "\u{1EA4}\u{1E68}gj\u{1E05}\u{1ECB} \u{0E1B}\u{0E31}\u{0E49}".into();
            sv.names_changed();
            sv.selection.set_only(Some(2));
            sv.focus_ring = true;
            sv.marquee = Some(Rect::new(40, 60, 151, 75));
            sv.edit = Some((3, TextEdit::new("renamed", true)));
            sweep(&format!("{name}, {mode:?}"), &mut sv, &theme, &text);
        }
    }
}

fn sweep_lists(look: Interface, settings: &Settings) {
    for (name, theme) in themes(look, settings) {
        let text = TextRenderer::load(&theme.fonts);
        let mut lv = listview::sample();
        lv.columns[0].width = 60;
        lv.selection.set_only(Some(1));
        sweep(&format!("{name}, list"), &mut lv, &theme, &text);
        lv.full_row = true;
        lv.checks = Some((0..lv.rows.len()).map(|i| i % 2 == 0).collect());
        lv.inactive = true;
        lv.left = 15;
        sweep(&format!("{name}, check list"), &mut lv, &theme, &text);
        let mut tree = listview::tree_sample();
        sweep(&format!("{name}, tree list"), &mut tree, &theme, &text);
    }
}

pub(crate) fn onyx() -> Settings {
    Settings { style: glass::Style::Onyx, ..Settings::default() }
}

#[test]
fn classic_views_draw_what_the_pointer_lit_alone() {
    sweep_views(Interface::Classic, &Settings::default());
}

#[test]
fn blue_views_draw_what_the_pointer_lit_alone() {
    sweep_views(Interface::Blue, &Settings::default());
}

#[test]
fn glass_views_draw_what_the_pointer_lit_alone() {
    sweep_views(Interface::Glass, &Settings::default());
}

#[test]
fn onyx_views_draw_what_the_pointer_lit_alone() {
    sweep_views(Interface::Glass, &onyx());
}

#[test]
fn classic_lists_draw_what_the_pointer_lit_alone() {
    sweep_lists(Interface::Classic, &Settings::default());
}

#[test]
fn blue_lists_draw_what_the_pointer_lit_alone() {
    sweep_lists(Interface::Blue, &Settings::default());
}

#[test]
fn glass_lists_draw_what_the_pointer_lit_alone() {
    sweep_lists(Interface::Glass, &Settings::default());
}

#[test]
fn onyx_lists_draw_what_the_pointer_lit_alone() {
    sweep_lists(Interface::Glass, &onyx());
}
