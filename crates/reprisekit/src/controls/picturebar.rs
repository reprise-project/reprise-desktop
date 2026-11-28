//! A picture viewer's control strip across its foot: Zoom In, Zoom Out and the size button, then
//! Previous and Next joined either side of a large round Slide Show button, then the two turns
//! and Delete, in a pill centred on the strip. A strip too narrow for the pill keeps Previous,
//! Slide Show and Next. The size button shows Actual Size while the picture is fitted and Fit to
//! Window otherwise. The keyboard steps through the live buttons left to right.

use crate::access::{self, Tree, accesskit};
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State};
use crate::theme::Color;
use accesskit::{NodeId, Role};

/// The strip's height; its art does not grow with text.
pub const HEIGHT: i32 = 62;
/// The pill, the joined Previous and Next, the round button and a glyph.
const PILL_H: i32 = 31;
const STEP_H: i32 = 25;
const ORB: i32 = 45;
const GLYPH: i32 = 16;
/// A glyph button's box, the gap between two, and the pill's inner ends.
const SLOT_W: i32 = 28;
const SLOT_H: i32 = 24;
const SLOT_GAP: i32 = 4;
const PILL_PAD: i32 = 14;
/// The room between a group of buttons and the joined Previous and Next, and before Delete.
const GROUP_GAP: i32 = 14;
const DELETE_GAP: i32 = 12;
/// The joined Previous and Next, the round button over their middle.
const STEP_W: i32 = 146;
/// Rows from the strip's top to the pill's and to the round button's.
const PILL_TOP: i32 = 16;
const ORB_TOP: i32 = 8;
/// Room kept either side of the pill before it falls back to the short strip.
const MARGIN: i32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    ZoomIn,
    ZoomOut,
    /// Actual Size while the picture is fitted, Fit to Window otherwise.
    Size,
    Previous,
    SlideShow,
    Next,
    RotateLeft,
    RotateRight,
    Delete,
}

impl Button {
    /// Left to right, the order the keyboard steps in.
    pub const ALL: [Button; 9] = [
        Button::ZoomIn,
        Button::ZoomOut,
        Button::Size,
        Button::Previous,
        Button::SlideShow,
        Button::Next,
        Button::RotateLeft,
        Button::RotateRight,
        Button::Delete,
    ];

    fn index(self) -> usize {
        Button::ALL.iter().position(|&b| b == self).unwrap_or(0)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PictureBar {
    /// Which of [`Button::ALL`] act; the rest draw greyed.
    pub live: [bool; 9],
    /// The picture fits the box: the size button offers Actual Size.
    pub fitted: bool,
    /// The button under the pointer.
    pub hot: Option<Button>,
    /// The button held.
    pub pressed: Option<Button>,
    /// The button the keyboard is on while the strip has the focus.
    pub focus: Option<Button>,
}

/// Keys the strip takes while it has the focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Prev,
    Next,
    First,
    Last,
    /// Enter or Space.
    Activate,
}

/// Where each part of a [`PictureBar`] lies, logical px.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub strip: Rect,
    pub pill: Rect,
    /// The joined Previous and Next.
    pub step: Rect,
    /// The shown buttons left to right; the round button's box is its square.
    pub buttons: Vec<(Button, Rect)>,
}

impl Layout {
    pub fn rect(&self, b: Button) -> Option<Rect> {
        self.buttons.iter().find(|(x, _)| *x == b).map(|(_, r)| *r)
    }
}

impl PictureBar {
    pub fn is_live(&self, b: Button) -> bool {
        self.live[b.index()]
    }

    pub fn set_live(&mut self, b: Button, on: bool) {
        self.live[b.index()] = on;
    }

    /// The shown live buttons, left to right.
    pub fn stops(&self, l: &Layout) -> Vec<Button> {
        (l.buttons.iter())
            .map(|&(b, _)| b)
            .filter(|&b| self.is_live(b))
            .collect()
    }

    /// Moves the keyboard by `k`, or answers Enter and Space with the button to run. `None` when
    /// the key moved the focus or found nothing to run.
    pub fn key(&mut self, k: Key, l: &Layout) -> Option<Button> {
        let stops = self.stops(l);
        let at = self.focus.and_then(|f| stops.iter().position(|&s| s == f));
        let last = stops.len().saturating_sub(1);
        let go = |i: usize| stops.get(i).copied();
        let to = match k {
            Key::Activate => return at.and(self.focus),
            Key::Prev => at.map_or(go(last), |i| go(i.saturating_sub(1))),
            Key::Next => at.map_or(go(0), |i| go((i + 1).min(last))),
            Key::First => go(0),
            Key::Last => go(last),
        };
        self.focus = to.or(self.focus);
        None
    }
}

/// The strip over the foot of `r`, its pill centred, or the short pill when the full one does not
/// fit.
pub fn layout(r: Rect) -> Layout {
    let strip = Rect::new(r.x, r.bottom() - HEIGHT, r.width, HEIGHT);
    let slot = |x: i32| Rect::new(x, strip.y + (HEIGHT - SLOT_H) / 2, SLOT_W, SLOT_H);
    let groups = 3 * SLOT_W + 2 * SLOT_GAP + GROUP_GAP;
    let after = GROUP_GAP + 2 * SLOT_W + SLOT_GAP + DELETE_GAP + SLOT_W;
    let full = 2 * PILL_PAD + groups + STEP_W + after;
    let short = 2 * PILL_PAD + STEP_W;
    let wide = r.width >= full + 2 * MARGIN;
    let w = if wide { full } else { short };
    let pill = Rect::new(r.x + (r.width - w) / 2, strip.y + PILL_TOP, w, PILL_H);
    let mut buttons = Vec::new();
    let mut x = pill.x + PILL_PAD;
    if wide {
        for b in [Button::ZoomIn, Button::ZoomOut, Button::Size] {
            buttons.push((b, slot(x)));
            x += SLOT_W + SLOT_GAP;
        }
        x += GROUP_GAP - SLOT_GAP;
    }
    let step = Rect::new(x, strip.y + (HEIGHT - STEP_H) / 2, STEP_W, STEP_H);
    let mid = step.x + STEP_W / 2;
    let orb = Rect::new(mid - ORB / 2, strip.y + ORB_TOP, ORB, ORB);
    buttons.push((
        Button::Previous,
        Rect::new(step.x, step.y, orb.x - step.x, STEP_H),
    ));
    buttons.push((Button::SlideShow, orb));
    buttons.push((
        Button::Next,
        Rect::new(orb.right(), step.y, step.right() - orb.right(), STEP_H),
    ));
    if wide {
        x = step.right() + GROUP_GAP;
        for b in [Button::RotateLeft, Button::RotateRight] {
            buttons.push((b, slot(x)));
            x += SLOT_W + SLOT_GAP;
        }
        buttons.push((Button::Delete, slot(x - SLOT_GAP + DELETE_GAP)));
    }
    Layout {
        strip,
        pill,
        step,
        buttons,
    }
}

/// The button at (`x`, `y`): the round one by its disc, which wins over the halves it overlaps.
pub fn hit(l: &Layout, x: i32, y: i32) -> Option<Button> {
    let orb = l.rect(Button::SlideShow)?;
    let r = f64::from(orb.width) / 2.0;
    let (dx, dy) = (
        f64::from(x) + 0.5 - (f64::from(orb.x) + r),
        f64::from(y) + 0.5 - (f64::from(orb.y) + r),
    );
    if dx.hypot(dy) <= r {
        return Some(Button::SlideShow);
    }
    (l.buttons.iter())
        .filter(|(b, _)| *b != Button::SlideShow)
        .find(|(_, r)| r.contains(x, y))
        .map(|&(b, _)| b)
}

fn state_of(bar: &PictureBar, b: Button) -> State {
    if !bar.is_live(b) {
        State::Disabled
    } else if bar.pressed == Some(b) {
        State::Pressed
    } else if bar.hot == Some(b) || bar.focus == Some(b) {
        State::Hot
    } else {
        State::Normal
    }
}

/// The frame of `Part::PictureGlyph` button `b` shows: zoom in, zoom out, fit, actual size,
/// previous, next, rotate left, rotate right, delete.
fn glyph_of(bar: &PictureBar, b: Button) -> Option<usize> {
    Some(match b {
        Button::ZoomIn => 0,
        Button::ZoomOut => 1,
        Button::Size if bar.fitted => 3,
        Button::Size => 2,
        Button::Previous => 4,
        Button::Next => 5,
        Button::RotateLeft => 6,
        Button::RotateRight => 7,
        Button::Delete => 8,
        Button::SlideShow => return None,
    })
}

/// The colour behind a picture in a look that draws the strip.
pub fn ground(p: &Paint) -> Option<Color> {
    let px = p.look.style()?.part(Part::PictureGround)?.atlas.get(0, 0);
    Some(Color::rgb((px >> 16) as u8, (px >> 8) as u8, px as u8))
}

/// Whether `p`'s look draws the strip.
pub fn shown(p: &Paint) -> bool {
    (p.look.style()).is_some_and(|st| {
        st.has_parts(&[
            Part::PictureStrip,
            Part::PicturePill,
            Part::PictureStep,
            Part::SlideShow,
            Part::PictureGlyph,
        ])
    })
}

pub fn draw(c: &mut Canvas, p: &Paint, bar: &PictureBar, l: &Layout) {
    let Some(st) = p.look.style() else {
        return;
    };
    let s = p.s;
    st.draw(c, l.strip.scaled(s), Part::PictureStrip, State::Normal, s);
    st.draw(c, l.pill.scaled(s), Part::PicturePill, State::Normal, s);
    let glyph = |c: &mut Canvas, b: Button, r: Rect| {
        let Some(g) = glyph_of(bar, b) else {
            return;
        };
        let state = match bar.is_live(b) {
            true => State::Normal,
            false => State::Disabled,
        };
        let at = Rect::new(
            r.x + (r.width - GLYPH) / 2,
            r.y + (r.height - GLYPH) / 2,
            GLYPH,
            GLYPH,
        );
        st.draw_nth(c, at.scaled(s), Part::PictureGlyph, state, g, s);
    };
    for &(b, r) in &l.buttons {
        match b {
            Button::SlideShow => {}
            Button::Previous | Button::Next => {
                let mid = l.step.x + STEP_W / 2;
                let half = match b {
                    Button::Previous => Rect::new(l.step.x, l.step.y, mid - l.step.x, STEP_H),
                    _ => Rect::new(mid, l.step.y, l.step.right() - mid, STEP_H),
                };
                let step = l.step.scaled(s);
                c.with_clip(half.scaled(s), |c| {
                    st.draw(c, step, Part::PictureStep, state_of(bar, b), s);
                });
                glyph(c, b, r);
            }
            _ => {
                let state = state_of(bar, b);
                if matches!(state, State::Hot | State::Pressed) {
                    st.draw(c, r.scaled(s), Part::CommandButton, state, s);
                }
                glyph(c, b, r);
            }
        }
    }
    if let Some(orb) = l.rect(Button::SlideShow) {
        let state = state_of(bar, Button::SlideShow);
        st.draw(c, orb.scaled(s), Part::SlideShow, state, s);
    }
}

/// The strip's `access` part: a toolbar of buttons named by `name`, greyed ones disabled.
pub fn access(
    bar: &PictureBar,
    l: &Layout,
    name: impl Fn(Button) -> String,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> NodeId {
    let id = tree.push(parent, key, access::node(Role::Toolbar, l.strip));
    for &(b, r) in &l.buttons {
        tree.push(id, b, access::button(r, &name(b), bar.is_live(b), false));
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::Mode;
    use crate::interface::Interface;
    use crate::interfaces::{theme_for, theme_with};

    fn all_live() -> PictureBar {
        PictureBar {
            live: [true; 9],
            fitted: true,
            ..PictureBar::default()
        }
    }

    fn glass(mode: Mode) -> crate::theme::Theme {
        let g = crate::glass::Settings {
            mode,
            ..Default::default()
        };
        theme_with(Interface::Glass, crate::blue::Variant::Blue, false, &g)
    }

    const W: i32 = 560;

    #[test]
    fn glass_art_fits_the_strip_and_its_glyph_frames_follow_the_buttons() {
        use crate::glass::picturebar as art;
        use art::Glyph;
        let sizes = (art::STRIP_H, art::PILL_H, art::STEP_H, art::ORB, art::GLYPH);
        assert_eq!((HEIGHT, PILL_H, STEP_H, ORB, GLYPH), sizes);
        let mut bar = all_live();
        let frame = |bar: &PictureBar, b| glyph_of(bar, b).unwrap();
        for (b, g) in [
            (Button::ZoomIn, Glyph::ZoomIn),
            (Button::ZoomOut, Glyph::ZoomOut),
            (Button::Size, Glyph::ActualSize),
            (Button::Previous, Glyph::Previous),
            (Button::Next, Glyph::Next),
            (Button::RotateLeft, Glyph::RotateLeft),
            (Button::RotateRight, Glyph::RotateRight),
            (Button::Delete, Glyph::Delete),
        ] {
            assert_eq!(frame(&bar, b), g.index(), "{b:?}");
        }
        bar.fitted = false;
        assert_eq!(frame(&bar, Button::Size), Glyph::Fit.index());
    }

    #[test]
    fn the_pill_centres_its_buttons_and_the_round_one_sits_over_the_joined_halves() {
        let l = layout(Rect::new(0, 100, W, 300));
        assert_eq!(l.strip, Rect::new(0, 400 - HEIGHT, W, HEIGHT));
        let order: Vec<Button> = l.buttons.iter().map(|&(b, _)| b).collect();
        assert_eq!(order, Button::ALL, "every button, left to right");
        assert_eq!(
            l.pill.x - l.strip.x,
            l.strip.right() - l.pill.right(),
            "the pill is centred"
        );
        assert_eq!(l.pill.height, PILL_H);
        let orb = l.rect(Button::SlideShow).unwrap();
        assert_eq!(orb.width, ORB);
        assert_eq!(
            orb.x + ORB / 2,
            l.step.x + STEP_W / 2,
            "centred on the halves"
        );
        let (prev, next) = (
            l.rect(Button::Previous).unwrap(),
            l.rect(Button::Next).unwrap(),
        );
        assert_eq!((prev.x, prev.right()), (l.step.x, orb.x));
        assert_eq!((next.x, next.right()), (orb.right(), l.step.right()));
        for (b, r) in &l.buttons {
            assert!(
                l.strip.contains(r.x, r.y) && l.strip.contains(r.right() - 1, r.bottom() - 1),
                "{b:?} lies in the strip"
            );
        }
        let delete = l.rect(Button::Delete).unwrap();
        assert_eq!(delete.right() + PILL_PAD, l.pill.right());
    }

    #[test]
    fn a_narrow_strip_keeps_previous_slide_show_and_next() {
        let l = layout(Rect::new(0, 0, 300, 200));
        let order: Vec<Button> = l.buttons.iter().map(|&(b, _)| b).collect();
        assert_eq!(order, [Button::Previous, Button::SlideShow, Button::Next]);
        assert_eq!(l.pill.width, 2 * PILL_PAD + STEP_W);
    }

    #[test]
    fn the_round_button_takes_its_disc_and_the_halves_the_rest() {
        let l = layout(Rect::new(0, 0, W, 200));
        let orb = l.rect(Button::SlideShow).unwrap();
        let (cx, cy) = (orb.x + ORB / 2, orb.y + ORB / 2);
        assert_eq!(hit(&l, cx, cy), Some(Button::SlideShow));
        assert_eq!(hit(&l, cx, orb.y), Some(Button::SlideShow), "its top");
        assert_eq!(
            hit(&l, orb.x, orb.y),
            None,
            "its box's corner is not the disc"
        );
        assert_eq!(hit(&l, l.step.x + 4, cy), Some(Button::Previous));
        assert_eq!(hit(&l, l.step.right() - 4, cy), Some(Button::Next));
        let zoom = l.rect(Button::ZoomIn).unwrap();
        assert_eq!(hit(&l, zoom.x + 2, zoom.y + 2), Some(Button::ZoomIn));
        assert_eq!(hit(&l, l.pill.x + 2, cy), None, "the pill's end");
    }

    #[test]
    fn keys_step_through_the_live_buttons_and_enter_runs_the_one_on() {
        let l = layout(Rect::new(0, 0, W, 200));
        let mut bar = all_live();
        bar.set_live(Button::ZoomOut, false);
        assert_eq!(bar.key(Key::Next, &l), None);
        assert_eq!(
            bar.focus,
            Some(Button::ZoomIn),
            "Next from nowhere starts left"
        );
        bar.key(Key::Next, &l);
        assert_eq!(bar.focus, Some(Button::Size), "a greyed button is passed");
        bar.key(Key::Last, &l);
        assert_eq!(bar.focus, Some(Button::Delete));
        bar.key(Key::Next, &l);
        assert_eq!(bar.focus, Some(Button::Delete), "the right end holds");
        bar.key(Key::Prev, &l);
        assert_eq!(bar.focus, Some(Button::RotateRight));
        assert_eq!(bar.key(Key::Activate, &l), Some(Button::RotateRight));
        bar.key(Key::First, &l);
        assert_eq!(bar.focus, Some(Button::ZoomIn));
    }

    #[test]
    fn access_names_each_button_and_greys_the_dead_ones() {
        let l = layout(Rect::new(0, 0, W, 200));
        let mut bar = all_live();
        bar.set_live(Button::Delete, false);
        let mut tree = Tree::new(access::node(Role::Window, Rect::new(0, 0, W, 200)));
        let bar_id = access(
            &bar,
            &l,
            |b| format!("{b:?}"),
            &mut tree,
            access::ROOT,
            "strip",
        );
        assert_eq!(tree.get(bar_id).map(|n| n.role()), Some(Role::Toolbar));
        for b in Button::ALL {
            let n = tree.find(Role::Button, &format!("{b:?}")).expect("named");
            let greyed = tree.get(n).unwrap().is_disabled();
            assert_eq!(greyed, b == Button::Delete, "{b:?}");
        }
    }

    fn render(bar: &PictureBar, mode: Mode, s: i32) -> Canvas {
        let base = glass(mode);
        let l = layout(Rect::new(0, 0, W, HEIGHT));
        let theme = base.scaled(s);
        let mut c = Canvas::new((W * s) as u32, (HEIGHT * s) as u32);
        draw(&mut c, &theme.paint(), bar, &l);
        c
    }

    fn states() -> Vec<(&'static str, PictureBar)> {
        let with = |f: &dyn Fn(&mut PictureBar)| {
            let mut b = all_live();
            f(&mut b);
            b
        };
        vec![
            ("rest", all_live()),
            ("zoom in hot", with(&|b| b.hot = Some(Button::ZoomIn))),
            ("zoom in held", with(&|b| b.pressed = Some(Button::ZoomIn))),
            ("previous hot", with(&|b| b.hot = Some(Button::Previous))),
            ("next held", with(&|b| b.pressed = Some(Button::Next))),
            ("slide show hot", with(&|b| b.hot = Some(Button::SlideShow))),
            (
                "slide show held",
                with(&|b| b.pressed = Some(Button::SlideShow)),
            ),
            (
                "keyboard on delete",
                with(&|b| b.focus = Some(Button::Delete)),
            ),
            ("zoomed", with(&|b| b.fitted = false)),
            (
                "one picture",
                with(&|b| {
                    b.set_live(Button::Previous, false);
                    b.set_live(Button::Next, false);
                }),
            ),
            ("nothing shown", PictureBar::default()),
        ]
    }

    #[test]
    fn picture_strip_pins_per_state_in_light_and_dark_at_scale_1_and_2() {
        let mut got = Vec::new();
        for mode in Mode::ALL {
            for s in [1, 2] {
                for (name, bar) in states() {
                    let c = render(&bar, mode, s);
                    got.push((format!("{name} {mode:?} {s}"), crate::pins::fnv(&c)));
                }
            }
        }
        crate::pins::check("picturebar", &got);
    }

    #[test]
    fn each_state_draws_apart_from_rest() {
        let rest = render(&all_live(), Mode::Light, 1);
        for (name, bar) in states().into_iter().skip(1) {
            assert_ne!(render(&bar, Mode::Light, 1).pixels, rest.pixels, "{name}");
        }
    }

    #[test]
    fn only_glass_draws_the_strip() {
        for (i, want) in [
            (Interface::Classic, false),
            (Interface::Blue, false),
            (Interface::Glass, true),
        ] {
            let t = theme_for(i);
            assert_eq!(shown(&t.paint()), want, "{i:?}");
            assert_eq!(ground(&t.paint()).is_some(), want, "{i:?}");
        }
    }
}
