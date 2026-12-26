//! The display switcher (Super+P): its model, access part and the Classic and Blue painter.
//! [`crate::projector`] holds the geometry and the pictures.

pub use crate::projector::*;

use crate::access::accesskit::{NodeId, Role, Toggled};
use crate::access::{self, Tree};
use crate::flyout;
use crate::projection::Projection;
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer};
use crate::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Next,
    Prev,
    Enter,
    Escape,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    Pick(Projection),
    Close,
}

/// Tiles are indexes into [`Projection::ALL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Projector {
    pub lit: usize,
    pub hot: Option<usize>,
    pub enabled: [bool; 4],
}

impl Projector {
    /// Lit on `current`, else the first tile; `connected` displays decide which tiles are live.
    pub fn new(current: Projection, connected: usize) -> Projector {
        Projector {
            lit: current.index().unwrap_or(0),
            hot: None,
            enabled: Projection::ALL.map(|p| p.available(connected)),
        }
    }

    pub fn choice(&self) -> Projection {
        Projection::ALL[self.lit]
    }

    /// Next and Prev skip greyed tiles and go round past the ends.
    pub fn key(&mut self, key: Key) -> Event {
        let n = self.enabled.len();
        let step = match key {
            Key::Escape => return Event::Close,
            Key::Enter if self.enabled[self.lit] => return Event::Pick(self.choice()),
            Key::Enter => return Event::None,
            Key::Next => 1,
            Key::Prev => n - 1,
        };
        let next = (1..=n).map(|k| (self.lit + k * step) % n).find(|&i| self.enabled[i]);
        match next {
            Some(i) if i != self.lit => {
                self.lit = i;
                Event::Redraw
            }
            _ => Event::None,
        }
    }

    /// The keyboard goes on from `tile`; a greyed one is not lit.
    pub fn light(&mut self, tile: usize) -> Event {
        if tile == self.lit || !self.enabled[tile] {
            return Event::None;
        }
        self.lit = tile;
        Event::Redraw
    }

    /// `None` is off every tile; a greyed tile takes no hot frame.
    pub fn hover(&mut self, tile: Option<usize>) -> Event {
        let tile = tile.filter(|&i| self.enabled[i]);
        if tile == self.hot {
            return Event::None;
        }
        self.hot = tile;
        Event::Redraw
    }

    pub fn click(&self, tile: Option<usize>) -> Event {
        match tile {
            Some(i) if self.enabled[i] => Event::Pick(Projection::ALL[i]),
            _ => Event::None,
        }
    }
}

/// `layout` is in device pixels at `theme.scale`.
pub fn draw(theme: &Theme, text: &TextRenderer, layout: &ProjectorLayout, p: &Projector) -> Canvas {
    let cs = &theme.colors;
    let s = layout.scale;
    let size = theme.fonts.size_px;
    let mut c = Canvas::new(layout.width.max(1) as u32, layout.height.max(1) as u32);
    let all = Rect::new(0, 0, layout.width, layout.height);
    flyout::draw_panel(theme, &mut c, all, cs.button_face, flyout::Backdrop::None);
    for (i, choice) in Projection::ALL.into_iter().enumerate() {
        let (ink, caption_ink) = if p.enabled[i] {
            let ink = Ink { frame: cs.button_text, screen: Some(cs.background), mark: cs.window };
            (ink, cs.button_text)
        } else {
            let ink = Ink { frame: cs.gray_text, screen: None, mark: cs.gray_text };
            (ink, cs.gray_text)
        };
        let digit = layout.units.base_px(size);
        draw_picture(&mut c, text, digit, layout.picture(i), choice, &ink, s);
        let caption = layout.caption(i);
        let label = choice.label();
        let label = text.ellipsize(&label, caption.width, false, size);
        text.draw(&mut c, caption, &label, false, caption_ink, Align::Center, size);
        let ring = if i == p.lit {
            2
        } else if p.hot == Some(i) {
            1
        } else {
            0
        };
        if ring > 0 {
            c.ring_t(layout.tiles[i], cs.hilight, cs.hilight, ring * s);
        }
    }
    c
}

/// Returns the lit tile's node.
pub fn access(layout: &ProjectorLayout, p: &Projector, tree: &mut Tree, parent: NodeId) -> NodeId {
    let mut lit = parent;
    for (i, (choice, tile)) in Projection::ALL.into_iter().zip(layout.tiles).enumerate() {
        let on = i == p.lit;
        let label = choice.label();
        let mut node =
            access::toggle(Role::RadioButton, tile, &label, Toggled::from(on), p.enabled[i]);
        node.set_selected(on);
        let id = tree.push(parent, i, node);
        if on {
            lit = id;
        }
    }
    lit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces::{draw_projector, theme_for};
    use crate::theme::{Color, FontConfig, TextUnits};

    fn text() -> TextRenderer {
        TextRenderer::load(&FontConfig::default())
    }

    fn any_px(c: &Canvas, r: Rect, f: impl Fn(u32) -> bool) -> bool {
        (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| f(c.get(x, y))))
    }

    use crate::pins::fnv;

    #[test]
    fn it_opens_lit_on_the_current_choice_with_the_unreachable_ones_greyed() {
        let p = Projector::new(Projection::Only(1), 2);
        assert_eq!((p.lit, p.hot, p.enabled), (3, None, [true; 4]));
        assert_eq!(p.choice(), Projection::Only(1));
        let one = Projector::new(Projection::Only(0), 1);
        assert_eq!(one.enabled, [false, false, true, false]);
        assert_eq!(Projector::new(Projection::Only(4), 5).lit, 0, "no tile");
    }

    #[test]
    fn next_and_prev_skip_greyed_tiles_and_wrap() {
        let mut p = Projector { lit: 2, hot: None, enabled: [true, false, true, false] };
        assert_eq!(p.key(Key::Next), Event::Redraw);
        assert_eq!(p.lit, 0, "past the greyed Only 2, round to Extend");
        p.key(Key::Next);
        assert_eq!(p.lit, 2, "past the greyed Duplicate");
        p.key(Key::Prev);
        assert_eq!(p.lit, 0);
        p.key(Key::Prev);
        assert_eq!(p.lit, 2, "round from the first back to the last enabled");
        let mut alone = Projector::new(Projection::Only(0), 1);
        assert_eq!(alone.key(Key::Next), Event::None, "the only enabled tile");
    }

    #[test]
    fn enter_picks_the_lit_tile_unless_greyed_and_escape_closes() {
        let mut p = Projector::new(Projection::Duplicate, 2);
        assert_eq!(p.key(Key::Enter), Event::Pick(Projection::Duplicate));
        let mut stale = Projector::new(Projection::Extend, 1);
        assert_eq!(stale.key(Key::Enter), Event::None, "Extend with one display");
        stale.key(Key::Next);
        assert_eq!(stale.key(Key::Enter), Event::Pick(Projection::Only(0)));
        assert_eq!(stale.key(Key::Escape), Event::Close);
    }

    #[test]
    fn the_pointer_frames_an_enabled_tile_and_a_click_picks_it() {
        let mut p = Projector::new(Projection::Only(0), 1);
        assert_eq!(p.hover(Some(2)), Event::Redraw);
        assert_eq!(p.hover(Some(2)), Event::None);
        assert_eq!(p.hover(Some(0)), Event::Redraw, "off onto a greyed tile");
        assert_eq!(p.hot, None);
        assert_eq!(p.hover(None), Event::None);
        assert_eq!(p.click(Some(2)), Event::Pick(Projection::Only(0)));
        assert_eq!(p.click(Some(3)), Event::None, "greyed");
        assert_eq!(p.click(None), Event::None);
        assert_eq!(p.lit, 2, "the pointer leaves the lit tile alone");
    }

    #[test]
    fn a_greyed_caption_fades_and_lit_hot_and_plain_tiles_differ() {
        let text = text();
        let l = ProjectorLayout::compute(TextUnits::ONE);
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let t = theme_for(i);
            let ink = match i {
                Interface::Glass => t.look.style().unwrap().caption_text.color,
                _ => t.colors.button_text,
            };
            let c = draw_projector(&t, &l, &text, &Projector::new(Projection::Only(0), 1));
            let inked = |tile| any_px(&c, l.caption(tile), |px| px == ink.argb());
            assert!(inked(2) && !inked(0), "{i:?}: Extend is greyed");
            if i == Interface::Glass {
                assert_eq!(c.get(0, 0) >> 24, 0, "the cut corner is clear");
            }
            let p = Projector { hot: Some(1), ..Projector::new(Projection::Only(1), 2) };
            let c = draw_projector(&t, &l, &text, &p);
            let corner = |tile: usize| {
                let r = l.tiles[tile];
                [0, 1, 2, 3].map(|d| c.get(r.x + d, r.y + d))
            };
            let (lit, hot, plain) = (corner(3), corner(1), corner(0));
            assert!(lit != plain && hot != plain && lit != hot, "{i:?}");
        }
    }

    #[test]
    fn each_state_is_pinned_in_every_look_at_scale_1_and_2() {
        crate::pins::fonts();
        let text = text();
        let states = [
            ("lit", Projector::new(Projection::Extend, 2)),
            ("hot", Projector { hot: Some(2), ..Projector::new(Projection::Duplicate, 2) }),
            ("greyed", Projector::new(Projection::Only(0), 1)),
        ];
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let t = theme_for(i).scaled(s);
                let l = ProjectorLayout::compute(TextUnits::ONE).scaled(s);
                for (state, p) in &states {
                    let c = draw_projector(&t, &l, &text, p);
                    got.push((format!("{i:?} {s} {state}"), fnv(&c)));
                }
            }
        }
        crate::pins::check("controls/projector", &got);
    }

    #[test]
    fn glass_lights_its_screens_in_the_accent_and_pins_ruby() {
        use crate::glass::{Mode, Settings};
        let text = text();
        let mut got = Vec::new();
        for mode in Mode::ALL {
            let ruby = Settings {
                color: Color::rgb(201, 24, 15),
                intensity: 100,
                mode,
                ..Settings::default()
            };
            let t = crate::interfaces::theme_with(
                Interface::Glass,
                crate::blue::Variant::Blue,
                false,
                &ruby,
            );
            let accent = t.look.style().and_then(|s| s.glass).expect("glass").accent;
            let blue = t.colors.hilight;
            assert_ne!(accent, blue, "Ruby turns the accent");
            for s in [1, 2] {
                let t = t.scaled(s);
                let l = ProjectorLayout::compute(TextUnits::ONE).scaled(s);
                let c = draw_projector(&t, &l, &text, &Projector::new(Projection::Extend, 2));
                got.push((format!("Glass ruby 100 {mode:?} {s} lit"), fnv(&c)));
            }
        }
        crate::pins::check("controls/projector_ruby", &got);
    }

    #[test]
    fn access_names_a_radio_per_tile_and_checks_the_lit_one() {
        let l = ProjectorLayout::compute(TextUnits::ONE);
        let mut tree = Tree::window("Display switcher", (l.width, l.height));
        let p = Projector::new(Projection::Only(0), 1);
        let lit = access(&l, &p, &mut tree, access::ROOT);
        assert_eq!(tree.find(Role::RadioButton, "Only 1"), Some(lit));
        let n = tree.get(lit).unwrap();
        assert_eq!(n.toggled(), Some(Toggled::True));
        assert_eq!(n.is_selected(), Some(true));
        let extend = tree.find(Role::RadioButton, "Extend").unwrap();
        let n = tree.get(extend).unwrap();
        assert!(n.is_disabled());
        assert_eq!(n.toggled(), Some(Toggled::False));
        assert!(tree.find(Role::RadioButton, "Only 2").is_some());
        assert!(tree.find(Role::RadioButton, "Duplicate").is_some());
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_projector() {
        let text = text();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let p = Projector {
                    hot: Some(1),
                    enabled: [true, true, true, false],
                    ..Projector::new(Projection::Only(0), 2)
                };
                let t = theme_for(i).scaled(s);
                let l = ProjectorLayout::compute(TextUnits::ONE).scaled(s);
                let c = draw_projector(&t, &l, &text, &p);
                let mut bg = Canvas::new(c.width, c.height);
                bg.fill_rect(bg.bounds(), Color::rgb(0x80, 0x80, 0x80));
                bg.blit_over(0, 0, &c);
                crate::raster::write_preview(&bg, &format!("projector-{i:?}-{s}.png"));
            }
        }
    }
}
