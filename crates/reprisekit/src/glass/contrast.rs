//! High Contrast under Glass and Onyx (`[appearance] color_scheme` naming one of the four High
//! Contrast schemes). The style is built as light Frosted glass, opaque, then every part's art is
//! redrawn in two of the scheme's colours: a ground (the face, window or caption colour) and an
//! ink (its text colour). A pixel near the art's face lightness takes the ground, one far from it
//! the ink, so gloss and tint flatten into the ground while outlines and glyphs keep their shape.
//! Lit, focused and held states draw their ink in the highlight colour; a held button, arrow, key,
//! header, drop-down list or combo drop and an open, held or flashing task button fill with it,
//! and the open tab keeps the rest inks. A default push button has a second ring inside its
//! outline past a gap in the face; where the highlight is the text colour, a hovered button, spin
//! arrow, key or tab has an outline [`FLAT_HOT_RING`] wide. A command box, a header item and the
//! Start panel's lit rows are drawn from geometry: the face (a header item with a divider in the
//! text colour), outlined in the highlight when hovered, filled with it when held; a lit row is
//! the face in a ring of the text colour. A hot menu item and a hot or open menu bar title fill
//! with the highlight under the highlight text. Text, address and search fields are drawn flat
//! with an edge in the text colour, widened when lit; list frames and wells are a line in it, and
//! a scroll track has one down each long edge. The Start panel's glyphs and rules are solid in
//! the text colour, and items are unboxed. The taskbar is the face under a rule, the command bar
//! the face over one; lights and glows are dropped. Text, menus, panes and popups take the
//! scheme's colours, balloons and notifications its window colours.

use std::collections::HashMap;
use std::sync::Arc;

use super::dark::SHADOW_LIGHTNESS;
use crate::oklab::{channels as rgb, lab as oklab, premultiply, smoothstep, srgb, unpremultiply};
use crate::raster::Canvas;
use crate::shape::{Px, over, pack, premul, ring, shares, unpack};
use crate::style::{Part, PartImage, State};
use crate::theme::{Color, ColorScheme};

/// One of the High Contrast schemes, worn by Glass or Onyx, declared in [`Contrast::ALL`]'s order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Contrast {
    One,
    Two,
    Black,
    White,
}

impl Contrast {
    pub const ALL: [Contrast; 4] = [
        Contrast::One,
        Contrast::Two,
        Contrast::Black,
        Contrast::White,
    ];

    /// The scheme's name, as `[appearance] color_scheme` holds it.
    pub fn name(self) -> &'static str {
        match self {
            Contrast::One => "High Contrast #1",
            Contrast::Two => "High Contrast #2",
            Contrast::Black => "High Contrast Black",
            Contrast::White => "High Contrast White",
        }
    }

    pub fn named(name: &str) -> Option<Contrast> {
        Contrast::ALL.into_iter().find(|c| c.name() == name)
    }

    pub fn colors(self) -> ColorScheme {
        crate::schemes::scheme(self.name()).expect("every High Contrast scheme is a scheme")
    }
}

/// The two colours a part's frame is redrawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Inks {
    pub ground: Color,
    pub ink: Color,
    pub fill: Fill,
}

/// How a frame takes its [`Inks`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fill {
    /// Each pixel turns from the ground to the ink by how far its lightness lies from the face.
    Art,
    /// The ground alone, its alpha lifted fourfold wherever the frame is drawn.
    Ground,
}

/// What a part stands for, which picks its ground and ink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// The window frame and the glass that runs from it: the caption colours.
    Caption,
    /// A field, list or view: the window colour.
    Field,
    Menu,
    Tooltip,
    /// A task button: held, open and flashing ones fill with the highlight colour, their label
    /// inked to match ([`restyle`]).
    Task,
    /// A bar's ground: the face colour, the taskbar with an ink rule along its inner edge, the
    /// command bar along its foot.
    Bar,
    /// A light or glow: nothing.
    Glow,
    /// Everything else: the face colour.
    Face,
}

fn role(part: Part) -> Role {
    use Part::*;
    match part {
        Caption | MaxCaption | FrameLeft | FrameRight | FrameBottom | WindowSheet
        | WindowOutline | ClientGlass | MaxClientGlass | ClientTopEdge => Role::Caption,
        EditBorder | ListBorder | WellFrame | ComboList | CrumbField | SearchField | ListItem
        | PlacesTile | BalloonClose => Role::Field,
        MenuItem | MenuCheck | MenuCheckMark | MenuRadioMark | MenuBar => Role::Menu,
        Tooltip => Role::Tooltip,
        TaskButton | TaskStack | TaskLabel | TaskLabelEdge | PagerTile => Role::Task,
        Taskbar | TrayArea | LabelRow | SlotBand | CommandBar => Role::Bar,
        SlotLight | PagerLight | SlotEdge => Role::Glow,
        _ => Role::Face,
    }
}

/// A button whose held frame fills with the highlight, its glyph and label in the highlight text.
fn held_fills(part: Part) -> bool {
    use Part::*;
    matches!(
        part,
        PushButton
            | ScrollArrowUp
            | ScrollArrowDown
            | ScrollArrowLeft
            | ScrollArrowRight
            | SpinUp
            | SpinDown
            | StartShutdown
            | StartShutdownArrow
            | ComboList
            | ComboDrop
            | CalcDigit
            | CalcOperator
            | CalcMemory
            | ToolbarButton
            | ToolbarDrop
            | CommandButton
            | HeaderItem
    )
}

/// The ground and ink `part` takes in `state`.
pub(super) fn inks(cs: &ColorScheme, part: Part, state: State) -> Inks {
    use State::*;
    let (ground, ink) = match role(part) {
        Role::Caption if matches!(state, Inactive | InactiveHot) => {
            (cs.inactive_title, cs.inactive_title_text)
        }
        Role::Caption => (cs.active_title, cs.title_text),
        Role::Field => (cs.window, cs.window_text),
        Role::Menu => (cs.menu, cs.menu_text),
        Role::Tooltip => (cs.info_bk, cs.info_text),
        Role::Face | Role::Task | Role::Bar | Role::Glow => (cs.button_face, cs.button_text),
    };
    match state {
        Disabled => Inks {
            ground,
            ink: cs.gray_text,
            fill: Fill::Art,
        },
        Pressed | Checked | CheckedHot | Attention if role(part) == Role::Task => Inks {
            ground: cs.hilight,
            ink: cs.hilight_text,
            fill: Fill::Ground,
        },
        Pressed if held_fills(part) => Inks {
            ground: cs.hilight,
            ink: cs.hilight_text,
            fill: Fill::Art,
        },
        // The open tab joins its page, so it keeps the rest inks and a hovered tab stands apart.
        // A falling sort arrow's Checked is its direction.
        Checked if matches!(part, Part::TabItem | Part::HeaderSortArrow) => Inks {
            ground,
            ink,
            fill: Fill::Art,
        },
        Hot | BarHot | Focused | Default | Pulse | InactiveHot | Pressed | Checked | CheckedHot
        | Attention
            if role(part) != Role::Caption =>
        {
            Inks {
                ground,
                ink: cs.hilight,
                fill: Fill::Art,
            }
        }
        _ => Inks {
            ground,
            ink,
            fill: Fill::Art,
        },
    }
}

/// How far a pixel's lightness lies from its frame's face before it starts and ends turning
/// from the ground to the ink.
const SPREAD: (f32, f32) = (0.15, 0.19);

/// A frame whose opaque pixels cover less than this share of it is an outline: its face is
/// taken to be white, as the light art's are.
const SOLID_SHARE: f32 = 0.4;

const OPAQUE: u32 = 0xF0;

/// The alpha from which a pixel of the face turns opaque; fainter ones are edges and washes.
const FACE_FILLED: u32 = 0x40;

/// Frame `i` of `img`'s atlas as device px `(x, y, width, height)`.
fn frame_px(img: &PartImage, i: usize) -> (usize, usize, usize, usize) {
    let n = img.states.len().max(1);
    let k = img.atlas.scale() as usize;
    let (w, h) = (img.atlas.width as usize * k, img.atlas.height as usize * k);
    match img.layout {
        crate::style::Layout::Vertical => (0, i * (h / n), w, h / n),
        crate::style::Layout::Horizontal => (i * (w / n), 0, w / n, h),
    }
}

/// `img` redrawn in `inks` per state frame.
pub(super) fn recolor(mut img: PartImage, inks: impl Fn(State) -> Inks) -> PartImage {
    for i in 0..img.states.len().max(1) {
        let state = img.states.get(i).copied().unwrap_or(State::Normal);
        let frame = frame_px(&img, i);
        recolor_rect(&mut img.atlas, frame, inks(state));
    }
    img
}

fn recolor_rect(c: &mut Canvas, (x0, y0, w, h): (usize, usize, usize, usize), inks: Inks) {
    let stride = c.width as usize * c.scale() as usize;
    let rows = || (y0..y0 + h).flat_map(move |y| (x0..x0 + w).map(move |x| y * stride + x));
    if inks.fill == Fill::Ground {
        let ground = rgb(inks.ground);
        for i in rows() {
            let a = c.pixels[i] >> 24;
            if a > 0 {
                c.pixels[i] = premultiply(ground, (a * 4).min(255));
            }
        }
        return;
    }
    let mut solid: Vec<f32> = rows()
        .map(|i| c.pixels[i])
        .filter(|p| p >> 24 >= OPAQUE)
        .map(|p| oklab(unpremultiply(p))[0])
        .collect();
    let face = if (solid.len() as f32) < SOLID_SHARE * (w * h) as f32 {
        1.0
    } else {
        let mid = solid.len() / 2;
        *solid.select_nth_unstable_by(mid, f32::total_cmp).1
    };
    let lift = alpha_lift(rows().map(|i| c.pixels[i]));
    let ground = oklab(rgb(inks.ground));
    let ink = oklab(rgb(inks.ink));
    let mut seen: HashMap<u32, u32> = HashMap::new();
    for i in rows() {
        let px = c.pixels[i];
        c.pixels[i] = *seen.entry(px).or_insert_with(|| {
            let a = px >> 24;
            if a == 0 {
                return 0;
            }
            let l = oklab(unpremultiply(px))[0];
            if a < OPAQUE && l < SHADOW_LIGHTNESS && face > SHADOW_LIGHTNESS {
                return px;
            }
            let t = smoothstep(SPREAD.0, SPREAD.1, (l - face).abs());
            let mix = [0, 1, 2].map(|k| ground[k] + (ink[k] - ground[k]) * t);
            let a = match lift {
                // A face of glass is filled in, so a field or tile hides what lies under it.
                Some(_) if t == 0.0 && a >= FACE_FILLED => 0xFF,
                Some(k) => (a * k / 256).min(255),
                None => 0,
            };
            premultiply(srgb(mix), a)
        });
    }
}

/// `img` with its Pressed frame replaced by its Normal one: a held button's shaded art has no
/// face the recolouring can find, so it takes the resting art's face and glyph in its own inks.
/// A part whose Hot frame covers more than its Normal one takes the Hot frame instead: a toolbar
/// button draws no box at rest, a combo drop only its chevron.
fn held_as_rest(img: PartImage) -> PartImage {
    let at = |state| img.states.iter().position(|&s| s == state);
    let (Some(rest), Some(held)) = (at(State::Normal), at(State::Pressed)) else {
        return img;
    };
    let stride = img.atlas.width as usize * img.atlas.scale() as usize;
    let drawn = |i| {
        let (x, y, w, h) = frame_px(&img, i);
        (y..y + h)
            .flat_map(|y| &img.atlas.pixels[y * stride + x..][..w])
            .filter(|p| *p >> 24 > 0)
            .count()
    };
    let rest = match at(State::Hot) {
        Some(hot) if drawn(hot) > drawn(rest) => hot,
        _ => rest,
    };
    copy_frame(img, rest, held)
}

/// `img` with each Disabled frame replaced by the Normal one of the same check, for parts whose
/// greyed art is too pale for the recolouring to find, so the resting outline and glyph take the
/// greyed inks.
fn greyed_as_rest(mut img: PartImage) -> PartImage {
    let check = |i: usize| img.checks.get(i).copied();
    let pairs: Vec<(usize, usize)> = (0..img.states.len())
        .filter(|&i| img.states[i] == State::Disabled)
        .filter_map(|greyed| {
            let rest = (0..img.states.len())
                .find(|&i| img.states[i] == State::Normal && check(i) == check(greyed))?;
            Some((rest, greyed))
        })
        .collect();
    for (rest, greyed) in pairs {
        img = copy_frame(img, rest, greyed);
    }
    img
}

/// `img` with its Hot and Checked frames' top and bottom design rows cleared, so the crumb field's
/// [`FLAT_HOT_RING`] edge stays whole under a lit box. A Pressed box keeps its edge by design.
fn clear_ends(mut img: PartImage) -> PartImage {
    let stride = img.atlas.width as usize * img.atlas.scale() as usize;
    let rows = img.scale.max(1) as usize;
    for i in 0..img.states.len() {
        if !matches!(img.states[i], State::Hot | State::Checked) {
            continue;
        }
        let (x, y, w, h) = frame_px(&img, i);
        for row in (0..rows).chain(h.saturating_sub(rows)..h) {
            let at = (y + row) * stride + x;
            img.atlas.pixels[at..at + w].fill(0);
        }
    }
    img
}

/// A scroll track with a 1 px line down its two long edges (along its rows when `lying`), so its
/// extent shows on a ground of the face's colour: `ink` for each frame's state.
fn edged_track(mut img: PartImage, lying: bool, ink: impl Fn(State) -> Color) -> PartImage {
    let stride = img.atlas.width as usize * img.atlas.scale() as usize;
    let k = img.scale.max(1) as usize;
    for i in 0..img.states.len() {
        let ink = ink(img.states[i]);
        let (x0, y0, w, h) = frame_px(&img, i);
        for y in 0..h {
            for x in 0..w {
                let (at, across) = if lying { (y, h) } else { (x, w) };
                if at < k || at + k >= across {
                    img.atlas.pixels[(y0 + y) * stride + x0 + x] = ink.argb();
                }
            }
        }
    }
    img
}

/// `img` with frame `to`'s pixels replaced by frame `from`'s.
fn copy_frame(mut img: PartImage, from: usize, to: usize) -> PartImage {
    let stride = img.atlas.width as usize * img.atlas.scale() as usize;
    let ((fx, fy, w, h), (tx, ty, ..)) = (frame_px(&img, from), frame_px(&img, to));
    for y in 0..h {
        let at = (fy + y) * stride + fx;
        img.atlas
            .pixels
            .copy_within(at..at + w, (ty + y) * stride + tx);
    }
    img
}

/// How far a frame's alpha is raised, in 256ths, so translucent art reads as opaque: its faces
/// are lifted to full while edges keep their ramp. None clears a faint frame whole, a glow or a
/// wash that the scheme draws nothing for.
fn alpha_lift(px: impl Iterator<Item = u32>) -> Option<u32> {
    let mut alpha: Vec<u32> = px.map(|p| p >> 24).filter(|&a| a >= 0x10).collect();
    if alpha.is_empty() {
        return Some(256);
    }
    let at = alpha.len() * 3 / 4;
    let top = *alpha.select_nth_unstable(at).1;
    match top {
        OPAQUE.. => Some(256),
        0x80.. => Some(256 * 255 / top),
        _ => None,
    }
}

pub(super) type Recolor = Arc<dyn Fn(Part, PartImage) -> PartImage + Send + Sync>;

/// The recolouring every part of a style built for `c` goes through.
pub(super) fn recolorer(c: Contrast) -> Recolor {
    let cs = c.colors();
    Arc::new(move |part, img| match role(part) {
        Role::Bar => {
            let rule = match part {
                Part::Taskbar => Rule::Top,
                Part::CommandBar => Rule::Bottom,
                _ => Rule::None,
            };
            bar(img, inks(&cs, part, State::Normal), rule)
        }
        Role::Glow => clear(img),
        _ if matches!(part, Part::SwitcherSelect | Part::SwitcherHot) => {
            choice_box(img, part == Part::SwitcherSelect, &cs)
        }
        _ if matches!(part, Part::Radio | Part::CheckBox) => {
            flat_choice(img, part, |state| inks(&cs, part, state))
        }
        _ if matches!(part, Part::CommandButton | Part::HeaderItem) => flat_box(img, part, &cs),
        _ if part == Part::StartHotRight => {
            ringed_row(img, inks(&cs, part, State::Normal), RIGHT_ROW_OUTLINE)
        }
        _ if LEFT_ROWS.contains(&part) => {
            ringed_row(img, inks(&cs, part, State::Normal), LEFT_ROW_OUTLINE)
        }
        _ if matches!(part, Part::MenuItem | Part::MenuBarItem) => {
            lit_filled(recolor(img, |state| inks(&cs, part, state)), cs.hilight)
        }
        _ => {
            let img = match held_fills(part) {
                true => held_as_rest(img),
                false => img,
            };
            let img = match part {
                Part::SpinUp
                | Part::SpinDown
                | Part::PictureStep
                | Part::RibbonKeyTip
                | Part::MenuRadioMark
                | Part::SlideShow => greyed_as_rest(img),
                _ => img,
            };
            let img = recolor(img, |state| inks(&cs, part, state));
            let img = match part {
                Part::CrumbButton => clear_ends(img),
                Part::ScrollTrackV | Part::ScrollTrackH => {
                    let edge = |state| match state {
                        State::Disabled => cs.gray_text,
                        _ => cs.window_text,
                    };
                    edged_track(img, part == Part::ScrollTrackH, edge)
                }
                _ => img,
            };
            match outline(part) {
                Some(o) => cued(img, o, |state| inks(&cs, part, state)),
                None => img,
            }
        }
    })
}

/// Where a part's outline runs in its frame, from its art: design px in from the frame's left,
/// top, right and bottom edges (a negative one runs past the edge), and its corner radius.
#[derive(Clone, Copy)]
struct Outline {
    inset: [f64; 4],
    radius: f64,
}

/// The push button's box sits 1 px inside its frame.
const BUTTON_OUTLINE: Outline = Outline {
    inset: [1.0; 4],
    radius: super::sheet::BUTTON_RADIUS,
};
const SPIN_OUTLINE: Outline = Outline {
    inset: [0.0; 4],
    radius: 0.0,
};
const KEY_OUTLINE: Outline = Outline {
    inset: [0.0; 4],
    radius: super::calc::KEY_RADIUS,
};
/// A tab is open at its foot, so its outline runs on past the frame's bottom.
const TAB_OUTLINE: Outline = Outline {
    inset: [0.0, 0.0, 0.0, -FLAT_HOT_RING],
    radius: 0.0,
};
const COMMAND_OUTLINE: Outline = Outline {
    inset: [0.0; 4],
    radius: super::commandbar::BOX_RADIUS,
};
const HEADER_OUTLINE: Outline = Outline {
    inset: [0.0; 4],
    radius: 0.0,
};

/// The outline of a part whose lit art, flattened, keeps its rest shape.
fn outline(part: Part) -> Option<Outline> {
    use Part::*;
    match part {
        PushButton => Some(BUTTON_OUTLINE),
        SpinUp | SpinDown => Some(SPIN_OUTLINE),
        CalcDigit | CalcOperator | CalcMemory => Some(KEY_OUTLINE),
        TabItem => Some(TAB_OUTLINE),
        _ => None,
    }
}

/// A default frame's gap in the ground inside its outline, and the ring inside that, design px.
const DEFAULT_GAP: f64 = 1.0;
const DEFAULT_RING: f64 = 1.0;

/// A band of an [`Outline`]: from and to, design px in from it, and its colour.
type Band = (f64, f64, Color);

/// A frame's bands for `state` whose shape shows it: the outline, a gap and a second ring as the
/// default, and, where its ink is the rest ink (`plain`), the outline [`FLAT_HOT_RING`] wide when
/// lit.
fn cue_bands(state: State, Inks { ground, ink, .. }: Inks, plain: bool) -> Vec<Band> {
    let ring = 1.0 + DEFAULT_GAP;
    match state {
        State::Hot | State::BarHot | State::InactiveHot if plain => {
            vec![(0.0, FLAT_HOT_RING, ink)]
        }
        State::Default | State::Pulse => vec![
            (0.0, 1.0, ink),
            (1.0, ring, ground),
            (ring, ring + DEFAULT_RING, ink),
        ],
        _ => Vec::new(),
    }
}

/// `img` with [`cue_bands`] drawn over its frames.
fn cued(mut img: PartImage, o: Outline, inks: impl Fn(State) -> Inks) -> PartImage {
    let rest = inks(State::Normal).ink;
    let mut reach = 0.0_f64;
    for i in 0..img.states.len() {
        let lit = inks(img.states[i]);
        let bands = cue_bands(img.states[i], lit, lit.ink == rest);
        if !bands.is_empty() {
            reach = bands.iter().fold(reach, |m, b| m.max(b.1));
            let frame = frame_px(&img, i);
            paint_bands(&mut img, frame, o, &bands);
        }
    }
    // The bands sit in the grid's edges, so a frame drawn at any size keeps their width.
    let edge = o.inset.map(|v| (v + reach).ceil().max(0.0) as i32);
    let s = &mut img.sizing;
    s.left = s.left.max(edge[0]);
    s.top = s.top.max(edge[1]);
    s.right = s.right.max(edge[2]);
    s.bottom = s.bottom.max(edge[3]);
    img
}

/// The Start panel's lit right-column row sits 1 px inside its frame, rounded as a lit left-column
/// row is.
const RIGHT_ROW_OUTLINE: Outline = Outline {
    inset: [1.0; 4],
    radius: 3.0,
};

/// The Start panel's lit left-column rows, whose boxes fill their frames.
const LEFT_ROWS: [Part; 4] = [
    Part::StartHotLeft,
    Part::StartHotAll,
    Part::StartHotJump,
    Part::StartLitResult,
];
const LEFT_ROW_OUTLINE: Outline = Outline {
    inset: [0.0; 4],
    radius: 3.0,
};

/// A lit Start panel row in `inks` from geometry: the ground in a 1 px ring of the ink along `o`.
fn ringed_row(mut img: PartImage, inks: Inks, o: Outline) -> PartImage {
    let bands = [(0.0, 1.0, inks.ink), (1.0, f64::INFINITY, inks.ground)];
    for i in 0..img.states.len() {
        let frame = frame_px(&img, i);
        clear_frame(&mut img, frame);
        paint_bands(&mut img, frame, o, &bands);
    }
    img
}

/// `img` with its hot and open frames solid in `fill`, under the text [`restyle`] gives them.
fn lit_filled(mut img: PartImage, fill: Color) -> PartImage {
    let stride = img.atlas.width as usize * img.atlas.scale() as usize;
    let px = pack(premul(fill, 255));
    for i in 0..img.states.len() {
        if matches!(img.states[i], State::Hot | State::Pressed) {
            let (x, y, w, h) = frame_px(&img, i);
            for y in y..y + h {
                img.atlas.pixels[y * stride + x..][..w].fill(px);
            }
        }
    }
    img
}

/// The check box or radio button from geometry at the size of `img`'s frames: the ground in a
/// 1 px border of the ink, a hovered one's [`FLAT_HOT_RING`] wide where its ink is the rest ink,
/// holding the tick, dot or mixed square in the ink. The shaded art's middle lightness moves with
/// the mark and the size, so [`recolor`] can lose the border.
fn flat_choice(mut img: PartImage, part: Part, inks: impl Fn(State) -> Inks) -> PartImage {
    use super::controls::{DOT_SHARE, MIXED_INSET, tick};
    use crate::shape::ellipse;
    use crate::style::Check;
    let rest = inks(State::Normal).ink;
    let k = f64::from(img.scale.max(1));
    let stride = img.atlas.width as usize * img.atlas.scale() as usize;
    for i in 0..img.states.len() {
        let (x0, y0, w, h) = frame_px(&img, i);
        let state = img.states[i];
        let Inks { ground, ink, .. } = inks(state);
        let line = match state == State::Hot && ink == rest {
            true => FLAT_HOT_RING * k,
            false => k,
        };
        let side = w as f64;
        let check = img.checks.get(i).copied().unwrap_or(Check::Unchecked);
        let tick = tick(side);
        let square = |x: f64, y: f64, inset: f64| {
            let inside = |v: f64| v >= inset && v + 1.0 <= side - inset;
            f64::from(u8::from(inside(x) && inside(y)))
        };
        let disc = |x: f64, y: f64, r: f64| ellipse(x, y, side / 2.0, side / 2.0, r, r);
        for y in 0..h {
            for x in 0..w {
                let (px, py) = (x as f64, y as f64);
                let (whole, face, mark) = match (part, check) {
                    (Part::Radio, _) => (
                        disc(px, py, side / 2.0),
                        disc(px, py, side / 2.0 - line),
                        match check {
                            Check::Checked => disc(px, py, side / 2.0 * DOT_SHARE),
                            _ => 0.0,
                        },
                    ),
                    (_, _) => (
                        1.0,
                        square(px, py, line),
                        match check {
                            Check::Unchecked => 0.0,
                            Check::Checked => tick(px, py),
                            Check::Mixed => square(px, py, MIXED_INSET * k),
                        },
                    ),
                };
                let mark = mark.min(face);
                img.atlas.pixels[(y0 + y) * stride + x0 + x] = pack(shares(&[
                    (premul(ink, 255), whole - face + mark),
                    (premul(ground, 255), face - mark),
                ]));
            }
        }
    }
    img
}

/// The box round a switcher's picture, or its tile under the pointer, from geometry: the face in
/// a 1 px line of its text colour, the `chosen` one with a wide band of the highlight inside it.
/// The highlight alone is too dark on some schemes' face.
fn choice_box(mut img: PartImage, chosen: bool, cs: &ColorScheme) -> PartImage {
    let o = Outline {
        inset: [0.0; 4],
        radius: super::switcher::SELECT.radius,
    };
    let band = 1.0 + if chosen { CHOICE_BAND } else { 0.0 };
    let bands = [
        (0.0, 1.0, cs.button_text),
        (1.0, band, cs.hilight),
        (band, f64::INFINITY, cs.button_face),
    ];
    for i in 0..img.states.len() {
        let frame = frame_px(&img, i);
        clear_frame(&mut img, frame);
        paint_bands(&mut img, frame, o, &bands);
    }
    img
}

/// The highlight inside the line of a [`choice_box`], design px.
const CHOICE_BAND: f64 = 3.0;

fn clear_frame(img: &mut PartImage, (x, y, w, h): (usize, usize, usize, usize)) {
    let stride = img.atlas.width as usize * img.atlas.scale() as usize;
    for y in y..y + h {
        img.atlas.pixels[y * stride + x..][..w].fill(0);
    }
}

/// A command box or a header item in `cs` from geometry, its frames those `img` holds: clear at
/// rest (a header item the face with a divider on its trailing column, a sorted one's Checked
/// frame too), the face outlined in the highlight when hovered (a command box focused takes the
/// default's double frame), and filled with the highlight when held.
fn flat_box(mut img: PartImage, part: Part, cs: &ColorScheme) -> PartImage {
    let o = match part {
        Part::CommandButton => COMMAND_OUTLINE,
        _ => HEADER_OUTLINE,
    };
    let lit = inks(cs, part, State::Hot);
    let hot = match lit.ink == inks(cs, part, State::Normal).ink {
        true => FLAT_HOT_RING,
        false => 1.0,
    };
    let fill = |c: Color| (0.0, f64::INFINITY, c);
    let k = f64::from(img.scale.max(1));
    // The outline's rows sit in the grid's corners, so a box drawn at any height keeps them.
    let edge = FLAT_HOT_RING.ceil() as i32;
    img.sizing.top = img.sizing.top.max(edge);
    img.sizing.bottom = img.sizing.bottom.max(edge);
    for i in 0..img.states.len() {
        let frame = frame_px(&img, i);
        clear_frame(&mut img, frame);
        let face = cs.button_face;
        let divider = Outline {
            inset: [frame.2 as f64 / k - 1.0, 0.0, 0.0, 0.0],
            radius: 0.0,
        };
        let layers = match (part, img.states[i]) {
            (_, State::Pressed) => vec![(o, vec![fill(cs.hilight)])],
            (_, State::Hot) => vec![(o, vec![(0.0, hot, lit.ink), (hot, f64::INFINITY, face)])],
            (Part::CommandButton, State::Focused) => {
                let mut b = cue_bands(State::Default, lit, false);
                let inner = b.last().map_or(0.0, |b| b.1);
                b.push((inner, f64::INFINITY, face));
                vec![(o, b)]
            }
            (Part::HeaderItem, _) => {
                vec![(o, vec![fill(face)]), (divider, vec![fill(cs.button_text)])]
            }
            _ => Vec::new(),
        };
        for (o, bands) in layers {
            paint_bands(&mut img, frame, o, &bands);
        }
    }
    img
}

/// The bands of `o` laid over frame `(x, y, width, height)` (device px) of `img`, sharing the
/// pixels where they meet.
fn paint_bands(
    img: &mut PartImage,
    (x0, y0, w, h): (usize, usize, usize, usize),
    o: Outline,
    bands: &[Band],
) {
    let k = f64::from(img.scale.max(1));
    let c = &mut img.atlas;
    let stride = c.width as usize * c.scale() as usize;
    let [l, t, r, b] = o.inset.map(|v| v * k);
    let size = (w as f64 - l - r, h as f64 - t - b);
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f64 - l, y as f64 - t);
            let laid: Vec<(Px, f64)> = (bands.iter())
                .map(|&(from, to, ink)| {
                    let cover = ring(px, py, size, o.radius * k, (from * k, to * k));
                    (premul(ink, 255), cover)
                })
                .filter(|&(_, cover)| cover > 0.0)
                .collect();
            if !laid.is_empty() {
                let i = (y0 + y) * stride + x0 + x;
                c.pixels[i] = pack(over(shares(&laid), unpack(c.pixels[i])));
            }
        }
    }
}

/// A High Contrast Start orb pixel, `disc(r)` its coverage at radius `r`: the face in a text
/// outline, ringed in the highlight when lit, filled with it when held.
pub(super) fn flat_orb(
    cs: &ColorScheme,
    state: State,
    radius: f64,
    disc: impl Fn(f64) -> f64,
) -> Px {
    let (ring, fill, width) = match state {
        State::Hot => (cs.hilight, cs.button_face, FLAT_HOT_RING),
        State::Pressed => (cs.button_text, cs.hilight, 1.0),
        _ => (cs.button_text, cs.button_face, 1.0),
    };
    let opaque = |c: Color| crate::shape::premul(c, 255);
    let (outer, inner) = (disc(radius), disc(radius - width));
    crate::shape::shares(&[(opaque(ring), outer - inner), (opaque(fill), inner)])
}

/// The width of a lit orb's ring, and of a lit outline whose ink is its rest ink, design px.
pub(super) const FLAT_HOT_RING: f64 = 2.0;

/// The edge of a bar whose design px [`bar`] draws in the ink.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    None,
    Top,
    Bottom,
}

/// `img` filled with the ground wherever it is drawn, its `rule` edge in the ink.
fn bar(mut img: PartImage, inks: Inks, rule: Rule) -> PartImage {
    let k = img.atlas.scale() as usize;
    let w = img.atlas.width as usize * k;
    let rule_rows = img.scale.max(1) as usize;
    let n = img.states.len().max(1);
    let frame_h = img.atlas.height as usize * k / n;
    for (i, p) in img.atlas.pixels.iter_mut().enumerate() {
        let a = *p >> 24;
        if a == 0 {
            continue;
        }
        let row = (i / w) % frame_h;
        let ruled = match rule {
            Rule::None => false,
            Rule::Top => row < rule_rows,
            Rule::Bottom => row >= frame_h - rule_rows,
        };
        let c = match ruled {
            true => inks.ink,
            false => inks.ground,
        };
        *p = premultiply(rgb(c), a);
    }
    img
}

fn clear(mut img: PartImage) -> PartImage {
    img.atlas.pixels.fill(0);
    img
}

/// `st`, built as light Frosted glass ([`base`]), worn in `c`'s colours. A look that falls back
/// to Classic's drawing where it has none (popups, panes, the clock, task progress and badges,
/// the tray arrow) gets none here.
pub(super) fn restyle(st: crate::style::Style, c: Contrast) -> crate::style::Style {
    use crate::style::{MenuLook, PageInks};
    let cs = c.colors();
    let mut st = st.with_parts_mapped(recolorer(c)).with_task_spot(None);
    (st.task_progress, st.task_badge, st.tray_arrow) = (None, None, None);
    for (part, state) in st.text_color_keys() {
        st = st.with_text_color(part, state, inks(&cs, part, state).ink);
    }
    for state in [
        State::Pressed,
        State::Checked,
        State::CheckedHot,
        State::Attention,
    ] {
        st = st.with_text_color(Part::TaskButton, state, cs.hilight_text);
    }
    for (part, state) in [
        (Part::MenuItem, State::Hot),
        (Part::MenuBarItem, State::Hot),
        (Part::MenuBarItem, State::Pressed),
    ] {
        st = st.with_text_color(part, state, cs.hilight_text);
    }
    for part in [
        Part::PushButton,
        Part::StartShutdown,
        Part::ComboList,
        Part::CalcDigit,
        Part::CalcOperator,
        Part::CalcMemory,
        Part::ToolbarButton,
        Part::ToolbarDrop,
        Part::CommandButton,
        Part::HeaderItem,
    ] {
        st = st.with_text_color(part, State::Pressed, cs.hilight_text);
    }
    st.caption_text.color = cs.title_text;
    st.caption_text.inactive = cs.inactive_title_text;
    st.caption_title.glow = None;
    st.max_title = None;
    st.label_glow = None;
    st.panel_halo = None;
    st.task_glow = None;
    st.start_bloom = None;
    st.client_glass_edges = None;
    st.bar_text = cs.button_text;
    st.start_text.color = cs.button_text;
    st.start_text.inactive = cs.button_text;
    if let Some(g) = st.glass.as_mut() {
        g.accent = cs.hilight;
        g.panel.glyph_ink = g.panel.glyph_ink.map(|_| cs.button_text);
    }
    let text = cs.window_text;
    st.pane_inks = st.pane_inks.map(|_| text);
    st.pane_inks.greyed = cs.gray_text;
    let menu = |m: MenuLook| MenuLook {
        frame: cs.menu_text,
        ring: None,
        face: Some(cs.menu),
        gutter_fill: cs.menu,
        divider: (cs.menu_text, cs.menu),
        rule: (cs.menu_text, cs.menu),
        arrow: cs.menu_text,
        greyed: cs.gray_text,
        heading: cs.menu_text,
        shadow: None,
        ..m
    };
    st.menu = st.menu.map(menu);
    st.start_popup = st.start_popup.map(menu);
    st.page = st.page.map(|_| PageInks {
        heading: text,
        link: cs.hot_light,
        link_hot: cs.hot_light,
        rule: text,
        detail: text,
        list_frame: text,
        band_rule: [text; 5],
        band: cs.button_face,
        task: cs.hot_light,
        pane: [cs.window; 4],
        pane_text: None,
    });
    st.drop_list = st.drop_list.map(|_| crate::style::DropList {
        top: text,
        sides: text,
        bottom: text,
        top_corners: text,
        bottom_corners: text,
        shadow: None,
    });
    st.flyout = st.flyout.map(|f| crate::style::FlyoutLook {
        opaque_under: cs.button_face,
        ..f
    });
    st.dialog_band = st.dialog_band.map(|_| cs.button_text);
    st.notify = None;
    st.balloon = st.balloon.map(|b| crate::style::BalloonLook {
        frame: cs.window_text,
        fill: (cs.window, cs.window),
        title: cs.window_text,
        text: cs.window_text,
        cross_ink: (cs.window_text, cs.window_text),
        shadow: None,
        ..b
    });
    st.panes = None;
    st.caption_tabs = None;
    st.selection_box = None;
    st.workspace = None;
    st.dimmed_on_selection = None;
    st.copy_graph = None;
    st.copy_flight = None;
    st.clock_face = None;
    st.pie = None;
    st.perf = Some(super::perfgraph::CONTRAST);
    st.peak = None;
    // Unboxed, a selected item fills with the highlight under the highlight text, apart from
    // the focus ring.
    st.controls.item_box = false;
    st.chrome_colors = Some(cs.clone());
    st.high_contrast = true;
    st.colors = cs;
    st
}

/// The glass a High Contrast style is built over: `s`'s shape keys on light, opaque Frosted
/// glass of the first swatch.
pub(super) fn base(s: &super::Settings) -> super::Settings {
    let plain = super::Settings::default();
    super::Settings {
        color: plain.color,
        intensity: plain.intensity,
        transmission: plain.transmission,
        inactive_lift: plain.inactive_lift,
        transparency: false,
        mode: super::Mode::Light,
        material: super::Material::Frosted,
        ..*s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::{Settings, Style};

    fn style(look: Style, c: Contrast, d: i32) -> Arc<crate::style::Style> {
        framed(look, crate::glass::Frame::Rounded, c, d)
    }

    fn framed(
        look: Style,
        frame: crate::glass::Frame,
        c: Contrast,
        d: i32,
    ) -> Arc<crate::style::Style> {
        crate::glass::style(&Settings {
            style: look,
            frame,
            contrast: Some(c),
            ..Settings::default()
        })
        .at_scale(d)
    }

    /// The device pixel at (`fx`, `fy`) of `part`'s frame for `state`, as fractions of it.
    fn at(st: &crate::style::Style, part: Part, state: State, (fx, fy): (f32, f32)) -> u32 {
        let img = st.part(part).expect("the part is drawn");
        let f = img.frame(state);
        let k = img.atlas.scale();
        let (x, y) = (
            f.x * k + ((f.width * k) as f32 * fx) as i32,
            f.y * k + ((f.height * k) as f32 * fy) as i32,
        );
        img.atlas.pixels[(y * img.atlas.width as i32 * k + x) as usize]
    }

    #[test]
    fn every_scheme_is_named_and_found_by_its_name() {
        for c in Contrast::ALL {
            assert_eq!(Contrast::named(c.name()), Some(c));
            assert_eq!(crate::schemes::name_of(&c.colors()), Some(c.name()));
        }
        assert_eq!(Contrast::named("Brick"), None);
    }

    #[test]
    fn the_style_wears_the_scheme_and_draws_no_glow() {
        for c in Contrast::ALL {
            let cs = c.colors();
            let st = style(Style::Glass, c, 1);
            assert_eq!(st.colors, cs, "{}", c.name());
            assert_eq!(
                (st.caption_text.color, st.caption_text.inactive),
                (cs.title_text, cs.inactive_title_text)
            );
            assert!(st.caption_title.glow.is_none() && st.label_glow.is_none());
            assert!(st.task_spot().is_none() && st.task_glow.is_none());
            assert_eq!(
                st.text_color(Part::TaskButton, State::Checked),
                Some(cs.hilight_text)
            );
        }
    }

    #[test]
    fn the_caption_fills_with_the_title_colour_focused_and_not() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                let st = style(look, c, 1);
                let what = format!("{look:?} {}", c.name());
                for (state, want) in [
                    (State::Normal, cs.active_title),
                    (State::Inactive, cs.inactive_title),
                ] {
                    let px = at(&st, Part::Caption, state, (0.5, 0.5));
                    assert_eq!(px, want.argb(), "{what} {state:?}");
                }
            }
        }
    }

    #[test]
    fn a_button_is_the_face_inside_an_outline_in_its_text_colour() {
        for c in Contrast::ALL {
            let cs = c.colors();
            let st = style(Style::Glass, c, 1);
            let what = c.name();
            let mid = at(&st, Part::PushButton, State::Normal, (0.5, 0.5));
            assert_eq!(mid, cs.button_face.argb(), "{what}: the face");
            let img = st.part(Part::PushButton).unwrap();
            let f = img.frame(State::Normal);
            let y = f.y + f.height / 2;
            let row: Vec<u32> = (f.x..f.x + f.width / 2)
                .map(|x| img.atlas.pixels[(y * img.atlas.width as i32 + x) as usize])
                .collect();
            assert!(
                row.contains(&cs.button_text.argb()),
                "{what}: the outline is in the text colour, row {row:08x?}"
            );
        }
    }

    #[test]
    fn the_bar_is_the_face_under_a_rule_and_the_open_button_fills_with_the_highlight() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                let st = style(look, c, 1);
                let what = format!("{look:?} {}", c.name());
                assert_eq!(
                    at(&st, Part::Taskbar, State::Normal, (0.5, 0.0)),
                    cs.button_text.argb(),
                    "{what}: the rule"
                );
                assert_eq!(
                    at(&st, Part::Taskbar, State::Normal, (0.5, 0.5)),
                    cs.button_face.argb(),
                    "{what}: the ground"
                );
                assert_eq!(
                    at(&st, Part::TaskButton, State::Checked, (0.5, 0.5)),
                    cs.hilight.argb(),
                    "{what}: the open window's button"
                );
            }
        }
    }

    #[test]
    fn the_command_bar_is_the_face_over_a_rule_in_the_text_colour() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let st = style(look, c, d);
                    let what = format!("{look:?} {} @{d}", c.name());
                    let (rows, k) = rows(&st, Part::CommandBar, State::Normal, 0);
                    let foot = rows.len() - k as usize;
                    for (y, row) in rows.iter().enumerate() {
                        let want = match y < foot {
                            true => cs.button_face.argb(),
                            false => cs.button_text.argb(),
                        };
                        assert!(
                            row.iter().all(|&p| p == want),
                            "{what}: row {y} is {want:08x}, {row:08x?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn back_and_forward_are_the_face_in_a_ring_under_a_solid_arrow() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let st = style(look, c, d);
                    for part in [Part::NavBack, Part::NavForward] {
                        let what = format!("{look:?} {} {part:?} @{d}", c.name());
                        let lit = (cs.hilight, cs.button_text, cs.hilight_text);
                        for (state, (ground, ring, arrow)) in [
                            (
                                State::Normal,
                                (cs.button_face, cs.button_text, cs.button_text),
                            ),
                            (State::Hot, lit),
                            (State::Pressed, lit),
                            (
                                State::Disabled,
                                (cs.button_face, cs.gray_text, cs.gray_text),
                            ),
                        ] {
                            let px = |f| at(&st, part, state, f);
                            assert_eq!(px((0.5, 0.5)), arrow.argb(), "{what} {state:?}: arrow");
                            assert_eq!(px((0.5, 0.16)), ground.argb(), "{what} {state:?}: face");
                            let (rows, k) = rows(&st, part, state, 0);
                            let (k, n) = (k as usize, rows.len());
                            let mid = n / 2;
                            let edges = [
                                (0..k).any(|y| rows[y][mid] == ring.argb()),
                                (n - k..n).any(|y| rows[y][mid] == ring.argb()),
                                (0..k).any(|x| rows[mid][x] == ring.argb()),
                                (n - k..n).any(|x| rows[mid][x] == ring.argb()),
                            ];
                            assert_eq!(edges, [true; 4], "{what} {state:?}: the ring all round");
                        }
                        let frame = |state| rows(&st, part, state, 0).0;
                        assert_ne!(frame(State::Hot), frame(State::Normal), "{what}: lit");
                        assert_ne!(frame(State::Pressed), frame(State::Hot), "{what}: held");
                        if d == 2 {
                            let img = st.part(part).unwrap();
                            let partial = (img.atlas.pixels.iter())
                                .filter(|p| (1..0xFF).contains(&(*p >> 24)));
                            assert!(partial.count() > 0, "{what}: the ball's edge is smooth");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn task_buttons_and_fields_keep_their_ground_with_distinct_states_and_clear_corners() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                let (one, two) = (style(look, c, 1), style(look, c, 2));
                let what = format!("{look:?} {}", c.name());
                // Over the bar, whose ground is the face, an idle or lit button keeps the face.
                let face = cs.button_face.argb();
                let on_bar = |px: u32| crate::raster::over_round(px, face);
                for state in [State::Normal, State::Hot] {
                    assert_eq!(
                        on_bar(at(&one, Part::TaskButton, state, (0.5, 0.5))),
                        face,
                        "{what}: a {state:?} task button is the face"
                    );
                }
                if one.part(Part::CrumbField).is_some() {
                    assert_eq!(
                        at(&one, Part::CrumbField, State::Normal, (0.5, 0.5)),
                        cs.window.argb(),
                        "{what}: the address field is the window colour"
                    );
                }
                assert_eq!(
                    at(&one, Part::Caption, State::Normal, (0.0, 0.0)) >> 24,
                    0,
                    "{what}: the caption's corner is clear"
                );
                for part in [
                    Part::Caption,
                    Part::PushButton,
                    Part::SpinUp,
                    Part::CalcDigit,
                    Part::TabItem,
                    Part::CommandButton,
                    Part::HeaderItem,
                    Part::TaskButton,
                ] {
                    let (a, b) = (one.part(part).unwrap(), two.part(part).unwrap());
                    assert_eq!(
                        (2 * a.atlas.width, 2 * a.atlas.height, a.sizing, a.content),
                        (b.atlas.width, b.atlas.height, b.sizing, b.content),
                        "{what} {part:?}: the atlas doubles on the same design grid"
                    );
                }
            }
        }
    }

    /// The device pixels of `part`'s `n`th frame for `state` as rows, with the scale it was
    /// painted at.
    fn rows(st: &crate::style::Style, part: Part, state: State, n: usize) -> (Vec<Vec<u32>>, i32) {
        let img = st.part(part).expect("the part is drawn");
        let f = img.frame_nth(state, n);
        let a = img.atlas.scale();
        let stride = img.atlas.width as i32 * a;
        let rows = (f.y * a..f.bottom() * a)
            .map(|y| {
                (f.x * a..f.right() * a)
                    .map(|x| img.atlas.pixels[(y * stride + x) as usize])
                    .collect()
            })
            .collect();
        (rows, img.scale)
    }

    /// The box round every `ink` pixel in columns `x0..x1` (design px) below the top outline and
    /// above the bottom one: (left, top, right, bottom), device px, inclusive.
    fn ink_box(rows: &[Vec<u32>], k: i32, (x0, x1): (i32, i32), ink: u32) -> (i32, i32, i32, i32) {
        let mut b = (i32::MAX, i32::MAX, -1, -1);
        for (y, row) in rows
            .iter()
            .enumerate()
            .skip(2 * k as usize)
            .take(rows.len() - 5 * k as usize)
        {
            for x in x0 * k..x1 * k {
                if row[x as usize] == ink {
                    let y = y as i32;
                    b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
                }
            }
        }
        b
    }

    #[test]
    fn square_caption_buttons_are_flat_with_whole_glyphs_and_a_lit_cell_in_the_highlight() {
        use crate::glass::square::{CLOSE_W, FILL_H, MIN_W};
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                let (face, text) = (cs.button_face.argb(), cs.button_text.argb());
                for d in [1, 2] {
                    let st = framed(look, crate::glass::Frame::Square, c, d);
                    let what = format!("{look:?} {} @{d}", c.name());
                    let close_cells = (2 * MIN_W + 2, 2 * MIN_W + CLOSE_W - 2);
                    let mut glyphs = Vec::new();
                    for state in [State::Normal, State::Inactive] {
                        let (rows, k) = rows(&st, Part::CaptionGroup, state, 0);
                        let px = |x: i32, y: i32| rows[(y * k) as usize][(x * k) as usize];
                        assert_eq!(px(MIN_W, 1), text, "{what} {state:?}: the top outline");
                        assert_eq!(
                            px(MIN_W - 1, FILL_H / 2),
                            text,
                            "{what} {state:?}: one rule between minimize and maximize"
                        );
                        assert_eq!(px(MIN_W, FILL_H / 2), face, "{what} {state:?}: beside it");
                        assert_eq!(px(2 * MIN_W + 4, FILL_H - 3), face, "{what} {state:?}");
                        let close = ink_box(&rows, k, close_cells, text);
                        assert!(
                            close.2 > close.0
                                && close.2 - close.0 < 12 * k
                                && close.3 - close.1 < 12 * k,
                            "{what} {state:?}: the close cell's ink is the X alone, {close:?}"
                        );
                        let (cx, cy) = ((close.0 + close.2) / 2, (close.1 + close.3) / 2);
                        assert_eq!(
                            rows[cy as usize][cx as usize], text,
                            "{what}: the X crosses"
                        );
                        glyphs.push(
                            [(2, MIN_W - 2), (MIN_W + 2, 2 * MIN_W - 2), close_cells]
                                .map(|cells| ink_box(&rows, k, cells, text)),
                        );
                    }
                    assert!(
                        glyphs[0].iter().all(|b| b.2 > b.0),
                        "{what}: every cell has its glyph, {:?}",
                        glyphs[0]
                    );
                    assert_eq!(
                        glyphs[0], glyphs[1],
                        "{what}: an inactive frame's glyphs are whole"
                    );
                    for part in [
                        Part::CaptionGroup,
                        Part::MaxCaptionGroup,
                        Part::MinCloseGroup,
                    ] {
                        assert_eq!(
                            rows(&st, part, State::Normal, 0),
                            rows(&st, part, State::Inactive, 0),
                            "{what} {part:?}: an unfocused frame's buttons are a focused one's"
                        );
                    }
                    let (help, k) = rows(&st, Part::HelpButton, State::Normal, 0);
                    let mid = &help[(FILL_H / 2 * k) as usize];
                    assert_eq!(
                        (mid[0], mid[mid.len() - 1]),
                        (text, face),
                        "{what}: the ? box leaves its right rule to close's left edge"
                    );
                    let (hot, k) = rows(&st, Part::CaptionGroup, State::Hot, 2);
                    let (held, _) = rows(&st, Part::CaptionGroup, State::Pressed, 2);
                    let at = |x: i32, y: i32| hot[(y * k) as usize][(x * k) as usize];
                    assert_eq!(
                        at(2 * MIN_W + 4, FILL_H - 3),
                        cs.hilight.argb(),
                        "{what}: lit"
                    );
                    let x = ink_box(&hot, k, close_cells, cs.hilight_text.argb());
                    assert!(
                        x.2 > x.0 && x.2 - x.0 < 12 * k,
                        "{what}: the lit X in the highlight text, {x:?}"
                    );
                    assert_ne!(hot, held, "{what}: held differs from lit");
                }
            }
        }
    }

    #[test]
    fn caption_boxes_keep_their_pixels_at_a_grown_side_in_each_scheme() {
        use crate::glass::Frame;
        let mut got = Vec::new();
        for (look, frame) in [
            (Style::Glass, Frame::Rounded),
            (Style::Onyx, Frame::Rounded),
            (Style::Glass, Frame::Square),
            (Style::Onyx, Frame::Square),
        ] {
            for c in Contrast::ALL {
                for d in [1, 2] {
                    let st = framed(look, frame, c, d);
                    let close = st.part(Part::CloseButton).expect("the part is drawn");
                    let side = close.frame(State::Normal).height / close.scale + 4;
                    let grown = st.at_button_side(side).expect("the grown side builds");
                    for (at, st) in [("", &st), (" grown", &grown)] {
                        for part in [
                            Part::CaptionGroup,
                            Part::MaxCaptionGroup,
                            Part::MinCloseGroup,
                            Part::CloseButton,
                            Part::HelpButton,
                        ] {
                            let img = st.part(part).expect("the part is drawn");
                            let square = if frame == Frame::Square {
                                " Square"
                            } else {
                                ""
                            };
                            let key = format!("{look:?}{square} {}{at} {part:?} @{d}", c.name());
                            got.push((key, crate::pins::fnv(&img.atlas)));
                        }
                    }
                }
            }
        }
        crate::pins::check("glass/contrast_sides", &got);
    }

    #[test]
    fn caption_buttons_are_flat_with_whole_glyphs_and_a_lit_cell_in_the_highlight() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                let (face, text) = (cs.button_face.argb(), cs.button_text.argb());
                for d in [1, 2] {
                    let st = style(look, c, d);
                    let what = format!("{look:?} {} @{d}", c.name());
                    for state in [State::Normal, State::Inactive] {
                        let (rows, k) = rows(&st, Part::CaptionGroup, state, 0);
                        let close = ink_box(&rows, k, (59, 101), text);
                        assert!(
                            close.2 - close.0 < 12 * k && close.3 - close.1 < 12 * k,
                            "{what} {state:?}: the close cell's ink is the X alone, {close:?}"
                        );
                        let (cx, cy) = ((close.0 + close.2) / 2, (close.1 + close.3) / 2);
                        assert_eq!(
                            rows[cy as usize][cx as usize], text,
                            "{what}: the X crosses"
                        );
                        let low = rows[(14 * k) as usize][(62 * k) as usize];
                        assert_eq!(low, face, "{what} {state:?}: the close cell's lower half");
                        let max = ink_box(&rows, k, (32, 54), text);
                        let top = &rows[max.1 as usize][max.0 as usize..=max.2 as usize];
                        assert!(
                            max.2 > max.0 && top.iter().all(|&p| p == text),
                            "{what} {state:?}: the maximize box's top edge is whole, {top:08x?}"
                        );
                    }
                    let (hot, k) = rows(&st, Part::CaptionGroup, State::Hot, 2);
                    let (held, _) = rows(&st, Part::CaptionGroup, State::Pressed, 2);
                    assert_eq!(hot[(14 * k) as usize][(62 * k) as usize], cs.hilight.argb());
                    assert_ne!(hot, held, "{what}: held differs from lit");
                    let (dialog, k) = rows(&st, Part::CloseButton, State::Inactive, 0);
                    let x = ink_box(&dialog, k, (4, 45), text);
                    assert!(
                        x.2 - x.0 < 12 * k,
                        "{what}: a dialog's close box shows the X alone, {x:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn shut_downs_arrow_is_solid_in_the_text_colour_on_the_face_lit_and_held_in_the_highlight() {
        for c in Contrast::ALL {
            let cs = c.colors();
            for d in [1, 2] {
                let st = style(Style::Glass, c, d);
                let what = format!("{} @{d}", c.name());
                for (state, ground, ink) in [
                    (State::Normal, cs.button_face, cs.button_text),
                    (State::Hot, cs.button_face, cs.hilight),
                    (State::Pressed, cs.hilight, cs.hilight_text),
                ] {
                    let (rows, k) = rows(&st, Part::StartShutdownArrow, state, 0);
                    let all = || rows.iter().flatten();
                    let inked = all().filter(|&&p| p == ink.argb()).count() as i32;
                    let face = all().filter(|&&p| p == ground.argb()).count() as i32;
                    assert!(
                        inked >= 20 * k * k,
                        "{what} {state:?}: the arrow and outline, {inked} px"
                    );
                    assert!(face > inked, "{what} {state:?}: on the ground, {face} px");
                }
                for part in [Part::StartShutdown, Part::StartShutdownArrow] {
                    assert_ne!(
                        rows(&st, part, State::Hot, 0),
                        rows(&st, part, State::Pressed, 0),
                        "{what} {part:?}: held differs from lit"
                    );
                }
            }
            assert_eq!(
                style(Style::Glass, c, 1).text_color(Part::StartShutdown, State::Pressed),
                Some(cs.hilight_text),
                "{}: the held label",
                c.name()
            );
        }
    }

    #[test]
    fn the_orb_is_the_face_in_an_outline_lit_with_a_ring_and_held_in_the_highlight() {
        for (look, width, diameter) in [
            (
                Style::Glass,
                super::super::orb::WIDTH,
                2 * super::super::orb::RADIUS as i32,
            ),
            (
                Style::Onyx,
                super::super::onyxorb::WIDTH,
                super::super::onyxorb::DIAMETER,
            ),
        ] {
            for c in Contrast::ALL {
                the_orb_is_flat(look, c, (width, diameter));
            }
        }
    }

    fn the_orb_is_flat(look: Style, c: Contrast, (width, diameter): (i32, i32)) {
        let cs = c.colors();
        for d in [1, 2] {
            let st = style(look, c, d);
            let k = st.part(Part::StartDisc).unwrap().scale;
            let px = |state, x: i32, y: i32| {
                rows(&st, Part::StartDisc, state, 0).0[y as usize][x as usize]
            };
            let (cx, cy) = (width / 2 * k, diameter / 2 * k);
            let what = format!("{look:?} {} @{d}", c.name());
            assert_eq!(
                px(State::Normal, cx, cy),
                cs.button_face.argb(),
                "{what}: the face"
            );
            assert_eq!(
                px(State::Normal, cx, k - 1),
                cs.button_text.argb(),
                "{what}: the outline"
            );
            assert_eq!(
                px(State::Hot, cx, k),
                cs.hilight.argb(),
                "{what}: lit, the ring"
            );
            assert_eq!(
                px(State::Pressed, cx, cy),
                cs.hilight.argb(),
                "{what}: held"
            );
            assert_eq!(
                st.text_color(Part::StartButton, State::Pressed),
                Some(cs.hilight_text),
                "{what}: the mark on the held orb"
            );
            if d == 2 {
                let orb = st.part(Part::StartButton).unwrap();
                let partial = (orb.atlas.pixels.iter()).filter(|p| (1..0xFF).contains(&(*p >> 24)));
                assert!(
                    partial.count() > 0,
                    "{what}: the orb's curve keeps its edge"
                );
            }
        }
    }

    /// The device pixels of `part`'s frame for `state`.
    fn frame(st: &crate::style::Style, part: Part, state: State) -> Vec<u32> {
        let img = st.part(part).expect("the part is drawn");
        let f = img.frame(state);
        let (k, w) = (
            img.atlas.scale(),
            img.atlas.width as i32 * img.atlas.scale(),
        );
        (f.y * k..(f.y + f.height) * k)
            .flat_map(|y| (f.x * k..(f.x + f.width) * k).map(move |x| (y * w + x) as usize))
            .map(|i| img.atlas.pixels[i])
            .collect()
    }

    const HELD_FILLS: [Part; 16] = [
        Part::PushButton,
        Part::ScrollArrowUp,
        Part::ScrollArrowDown,
        Part::ScrollArrowLeft,
        Part::ScrollArrowRight,
        Part::SpinUp,
        Part::SpinDown,
        Part::ComboList,
        Part::ComboDrop,
        Part::CalcDigit,
        Part::CalcOperator,
        Part::CalcMemory,
        Part::ToolbarButton,
        Part::ToolbarDrop,
        Part::CommandButton,
        Part::HeaderItem,
    ];

    /// Held parts whose art keeps no outline once flattened: only their label is inked.
    const BARE_FILLS: [Part; 2] = [Part::CommandButton, Part::HeaderItem];

    #[test]
    fn a_held_button_or_arrow_fills_with_the_highlight_under_its_text_and_differs_from_hot() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let st = style(look, c, d);
                    for part in HELD_FILLS {
                        let what = format!("{look:?} {} {part:?} @{d}", c.name());
                        let held = frame(&st, part, State::Pressed);
                        // A part that draws nothing at rest fills only its box.
                        let drawn = held.iter().filter(|&&p| p >> 24 > 0).count();
                        let share = |ink: Color| {
                            held.iter().filter(|&&p| p == ink.argb()).count() as f32 / drawn as f32
                        };
                        assert!(
                            share(cs.hilight) > 0.4,
                            "{what}: held fills with the highlight"
                        );
                        assert!(
                            BARE_FILLS.contains(&part) || share(cs.hilight_text) > 0.0,
                            "{what}: its ink is the highlight text"
                        );
                        assert_ne!(
                            held,
                            frame(&st, part, State::Hot),
                            "{what}: held is not hot"
                        );
                    }
                }
            }
        }
    }

    /// Parts drawn at rest, hovered, as the default and held.
    const LIT: [Part; 16] = [
        Part::PushButton,
        Part::ScrollArrowUp,
        Part::ScrollArrowDown,
        Part::ScrollArrowLeft,
        Part::ScrollArrowRight,
        Part::SpinUp,
        Part::SpinDown,
        Part::ComboDrop,
        Part::CalcDigit,
        Part::CalcOperator,
        Part::CalcMemory,
        Part::ToolbarButton,
        Part::ToolbarDrop,
        Part::CommandButton,
        Part::HeaderItem,
        Part::TabItem,
    ];

    /// A focused push button is the default's frame under the focus dots
    /// (`a_focused_push_button_shows_its_dots_in_the_label_ink_inside_each_frame`).
    const LIT_STATES: [State; 4] = [State::Normal, State::Hot, State::Default, State::Pressed];

    #[test]
    fn a_buttons_rest_hovered_default_and_held_frames_differ_by_a_line_in_each_scheme() {
        let mut same = Vec::new();
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                for d in [1, 2] {
                    let st = style(look, c, d);
                    for part in LIT {
                        let img = st.part(part).expect("the part is drawn");
                        let f = img.frame(State::Normal);
                        let line = (f.width.min(f.height) * img.atlas.scale()) as usize;
                        let states: Vec<State> = (LIT_STATES.into_iter())
                            .filter(|s| img.states.contains(s))
                            .collect();
                        for (i, &a) in states.iter().enumerate() {
                            for &b in &states[i + 1..] {
                                let (fa, fb) = (frame(&st, part, a), frame(&st, part, b));
                                let apart = fa.iter().zip(&fb).filter(|(p, q)| p != q).count();
                                if apart < line {
                                    let what = format!("{look:?} {} {part:?} @{d}", c.name());
                                    same.push(format!("{what}: {a:?} and {b:?}, {apart} px"));
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(
            same.is_empty(),
            "these frames differ by less than a line:\n{}",
            same.join("\n")
        );
    }

    /// The middle row of `part`'s frame for `state` at scale `d`, with the device px per design px.
    fn middle_row(look: Style, c: Contrast, part: Part, state: State, d: i32) -> (Vec<u32>, usize) {
        let (rows, k) = rows(&style(look, c, d), part, state, 0);
        (rows[rows.len() / 2].clone(), k as usize)
    }

    #[test]
    fn under_white_a_hovered_button_is_outlined_twice_as_wide_and_the_default_ringed_twice() {
        let cs = Contrast::White.colors();
        let (ink, face) = (cs.button_text.argb(), cs.button_face.argb());
        for look in [Style::Glass, Style::Onyx] {
            for d in [1, 2] {
                let what = format!("{look:?} @{d}");
                let (hot, k) = middle_row(look, Contrast::White, Part::PushButton, State::Hot, d);
                assert_eq!(hot[..k], vec![0; k], "{what}: clear outside the box");
                assert_eq!(hot[k..3 * k], vec![ink; 2 * k], "{what}: a 2 px outline");
                assert_eq!(hot[3 * k], face, "{what}: the face inside it");
                let (rest, _) =
                    middle_row(look, Contrast::White, Part::PushButton, State::Normal, d);
                assert_eq!(rest[2 * k], face, "{what}: at rest the outline is 1 px");
                for state in [State::Default, State::Pulse] {
                    let (row, _) = middle_row(look, Contrast::White, Part::PushButton, state, d);
                    let across: Vec<u32> = (1..5).map(|x| row[x * k]).collect();
                    assert_eq!(
                        across,
                        [ink, face, ink, face],
                        "{what} {state:?}: ink, ground, ink"
                    );
                    let end = row.len() - 1;
                    let back: Vec<u32> = (1..5).map(|x| row[end - x * k]).collect();
                    assert_eq!(
                        back,
                        [ink, face, ink, face],
                        "{what} {state:?}: on the right too"
                    );
                }
                for (part, at) in [(Part::SpinUp, 0), (Part::CalcDigit, 0), (Part::TabItem, 0)] {
                    let (hot, _) = middle_row(look, Contrast::White, part, State::Hot, d);
                    let (rest, _) = middle_row(look, Contrast::White, part, State::Normal, d);
                    let x = at + k;
                    assert_eq!((rest[x], hot[x]), (face, ink), "{what} {part:?}: lit 2 px");
                }
            }
        }
    }

    #[test]
    fn a_ringed_frame_keeps_clear_corners_and_smooth_curves_at_scale_2() {
        for look in [Style::Glass, Style::Onyx] {
            let st = style(look, Contrast::White, 2);
            for (part, state) in [
                (Part::PushButton, State::Hot),
                (Part::PushButton, State::Default),
                (Part::CalcDigit, State::Hot),
                (Part::StartHotRight, State::Normal),
            ] {
                let what = format!("{look:?} {part:?} {state:?}");
                let (rows, _) = rows(&st, part, state, 0);
                assert_eq!(rows[0][0] >> 24, 0, "{what}: the corner is clear");
                let cs = Contrast::White.colors();
                let flat = [0, cs.button_text.argb(), cs.button_face.argb()];
                let blended = rows.iter().flatten().filter(|p| !flat.contains(p)).count();
                assert!(blended > 0, "{what}: the curved rings blend at their edge");
            }
        }
    }

    #[test]
    fn command_boxes_and_header_items_are_scheme_colours_outlined_in_the_highlight_when_hovered() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                let inks =
                    [cs.button_face, cs.button_text, cs.hilight].map(|c| c.argb() & 0xFF_FFFF);
                let blend = |p: u32| {
                    let a = p >> 24;
                    let ch = |v: u32, s: u32| f64::from((v >> s) & 0xFF);
                    let rgb = |v: u32| [16, 8, 0].map(|s| ch(v, s));
                    let got = rgb(p).map(|v| v * 255.0 / f64::from(a));
                    inks.iter().any(|&x| {
                        inks.iter().any(|&y| {
                            let (x, y) = (rgb(x), rgb(y));
                            (0..=64).any(|t| {
                                let t = f64::from(t) / 64.0;
                                (0..3).all(|i| (x[i] + (y[i] - x[i]) * t - got[i]).abs() <= 3.0)
                            })
                        })
                    })
                };
                for d in [1, 2] {
                    let st = style(look, c, d);
                    for part in [Part::CommandButton, Part::HeaderItem] {
                        let what = format!("{look:?} {} {part:?} @{d}", c.name());
                        let img = st.part(part).unwrap();
                        let off = (img.atlas.pixels.iter()).find(|&&p| p >> 24 > 0 && !blend(p));
                        assert_eq!(off, None, "{what}: every pixel is the scheme's");
                        let (hot, k) = rows(&st, part, State::Hot, 0);
                        let (mid, k) = (hot.len() / 2, k as usize);
                        let w = hot[mid].len();
                        assert_eq!(
                            [hot[mid][0], hot[mid][w - 1], hot[mid][w / 2]],
                            [cs.hilight.argb(), cs.hilight.argb(), cs.button_face.argb()],
                            "{what}: the face outlined in the highlight"
                        );
                        let wide = cs.hilight == cs.button_text;
                        assert_eq!(hot[mid][k] == cs.hilight.argb(), wide, "{what}: its width");
                    }
                    let (rest, _) = rows(&st, Part::HeaderItem, State::Normal, 0);
                    let row = &rest[rest.len() / 2];
                    assert_eq!(
                        [row[0], row[row.len() - 1]],
                        [cs.button_face.argb(), cs.button_text.argb()],
                        "{look:?} {} @{d}: a resting header item's trailing divider",
                        c.name()
                    );
                }
            }
        }
    }

    #[test]
    fn a_hovered_header_item_and_tab_keep_their_outline_width_at_any_height() {
        // A tab is open at its foot, so only its top row is checked.
        let parts = [
            (
                Part::HeaderItem,
                [crate::controls::listview::HEADER_H, 24, 48],
                true,
            ),
            (Part::TabItem, [18, 27, 36], false),
        ];
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                let wide = match cs.hilight == cs.button_text {
                    true => 2,
                    false => 1,
                };
                for d in [1, 2] {
                    let st = style(look, c, d);
                    for (part, heights, foot) in parts {
                        for h in heights {
                            let (w, h) = (64 * d, h * d);
                            let mut canvas = Canvas::new(w as u32, h as u32);
                            let r = crate::raster::Rect::new(0, 0, w, h);
                            st.draw(&mut canvas, r, part, State::Hot, d);
                            let column: Vec<u32> = (0..h).map(|y| canvas.get(w / 2, y)).collect();
                            let lit = |rows: &mut dyn Iterator<Item = &u32>| {
                                rows.take_while(|&&p| p == cs.hilight.argb()).count()
                            };
                            let what = format!("{look:?} {} {part:?} @{d} {h} px high", c.name());
                            let want = (wide * d) as usize;
                            assert_eq!(lit(&mut column.iter()), want, "{what}: the top rows");
                            if foot {
                                assert_eq!(
                                    lit(&mut column.iter().rev()),
                                    want,
                                    "{what}: the bottom rows"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_focused_button_shows_its_dots_in_the_label_ink_inside_each_frame() {
        use crate::look::{Backdrop, Look, Paint};
        use crate::pointer::Interaction;
        use crate::raster::Rect;
        crate::pins::fonts();
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let lk = Look::Styled(style(look, c, d));
                    let p = Paint {
                        cs: &cs,
                        look: &lk,
                        s: d,
                        back: Backdrop::Face,
                        active: true,
                        access_keys: false,
                        maximized: false,
                        text: crate::theme::TextUnits::ONE,
                    };
                    let r = Rect::new(0, 0, 75 * d, 23 * d);
                    let st = lk.style().unwrap();
                    // The part, default, pointer, the frame drawn, the dots' inset, the ground
                    // under them and their ink. A key has no default frame, so its dots stay put.
                    let cases = [
                        (
                            Part::PushButton,
                            false,
                            Interaction::Idle,
                            State::Focused,
                            3,
                            cs.button_face,
                            cs.button_text,
                        ),
                        (
                            Part::PushButton,
                            true,
                            Interaction::Idle,
                            State::Default,
                            4,
                            cs.button_face,
                            cs.button_text,
                        ),
                        (
                            Part::CalcDigit,
                            true,
                            Interaction::Idle,
                            State::Default,
                            3,
                            cs.button_face,
                            cs.button_text,
                        ),
                        (
                            Part::PushButton,
                            false,
                            Interaction::Pressed,
                            State::Pressed,
                            3,
                            cs.hilight,
                            cs.hilight_text,
                        ),
                    ];
                    let mut rest = Canvas::new(r.width as u32, r.height as u32);
                    st.draw(&mut rest, r, Part::PushButton, State::Normal, d);
                    for (part, default, ptr, state, inset, ground, ink) in cases {
                        let mut plain = Canvas::new(r.width as u32, r.height as u32);
                        st.draw(&mut plain, r, part, state, d);
                        let mut focused = Canvas::new(r.width as u32, r.height as u32);
                        crate::look::styled::button::draw_part_button(
                            st,
                            part,
                            &mut focused,
                            &text,
                            &p,
                            r,
                            "",
                            default,
                            ptr,
                            true,
                            true,
                            11,
                        );
                        let what = format!(
                            "{look:?} {} {part:?} @{d} default {default} {ptr:?}",
                            c.name()
                        );
                        let changed: Vec<u32> = (plain.pixels.iter().zip(&focused.pixels))
                            .filter(|(a, b)| a != b)
                            .map(|(_, &b)| b)
                            .collect();
                        assert!(
                            changed.iter().all(|&p| p == ink.argb()),
                            "{what}: every dot is {:08x}, {changed:08x?}",
                            ink.argb()
                        );
                        let y = inset * d + d / 2;
                        let row = |c: &Canvas| -> Vec<u32> {
                            (inset * d..r.width - inset * d)
                                .map(|x| c.get(x, y))
                                .collect()
                        };
                        let (under, dots) = (row(&plain), row(&focused));
                        assert!(
                            under.iter().all(|&p| p == ground.argb()),
                            "{what}: the row {inset} px in is {:08x}, {under:08x?}",
                            ground.argb()
                        );
                        let inked = dots.iter().filter(|&&p| p == ink.argb()).count();
                        assert!(
                            inked * 3 > dots.len(),
                            "{what}: the dots {inset} px in, {inked} of {}",
                            dots.len()
                        );
                        if part == Part::PushButton {
                            let apart = (rest.pixels.iter().zip(&focused.pixels))
                                .filter(|(a, b)| a != b)
                                .count();
                            assert!(
                                apart * 3 > dots.len(),
                                "{what}: differs from the button at rest by {apart} px"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Whether premultiplied `px` is a blend of `a` and `b`, at any alpha.
    fn between(px: u32, a: Color, b: Color) -> bool {
        if px >> 24 == 0 {
            return true;
        }
        let (got, a, b) = (crate::oklab::unpremultiply(px), rgb(a), rgb(b));
        let k = (0..3)
            .max_by(|&i, &j| (b[i] - a[i]).abs().total_cmp(&(b[j] - a[j]).abs()))
            .unwrap();
        let t = match b[k] - a[k] {
            0.0 => 0.0,
            span => ((got[k] - a[k]) / span).clamp(0.0, 1.0),
        };
        (0..3).all(|i| (got[i] - (a[i] + (b[i] - a[i]) * t)).abs() <= 3.0 / 255.0)
    }

    #[test]
    fn the_nav_pill_and_fields_draw_only_scheme_colours_and_a_lit_field_keeps_its_edge() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let st = style(look, c, d);
                    let what = format!("{look:?} {} @{d}", c.name());
                    let (pill, _) = rows(&st, Part::NavPill, State::Normal, 0);
                    if look == Style::Onyx {
                        let clear = pill.iter().flatten().all(|&p| p == 0);
                        assert!(clear, "{what}: no pill joins Back and Forward");
                    } else {
                        let stray = pill
                            .iter()
                            .flatten()
                            .find(|&&p| !between(p, cs.button_face, cs.button_text));
                        assert!(
                            stray.is_none(),
                            "{what}: the pill is the face and the text colour, {stray:08x?}"
                        );
                        let (mid_x, mid_y) = (pill[0].len() / 2, pill.len() / 2);
                        let (top, bottom) = (pill[0][mid_x], pill[pill.len() - 1][mid_x]);
                        assert_eq!(top, cs.button_text.argb(), "{what}: pill top");
                        assert_eq!(bottom, cs.button_text.argb(), "{what}: pill bottom");
                        let face = pill[mid_y][mid_x];
                        assert_eq!(face, cs.button_face.argb(), "{what}: pill face");
                    }
                    // A field may sit on the caption colour, which every High Contrast highlight
                    // equals, so a lit field keeps the text colour and widens its edge.
                    let lit = (cs.window_text, FLAT_HOT_RING as i32);
                    let window = cs.window.argb();
                    for (part, face) in [
                        (Part::SearchField, window),
                        (Part::CrumbField, window),
                        (Part::EditBorder, 0),
                    ] {
                        for (state, (edge, width)) in [
                            (State::Normal, (cs.window_text, 1)),
                            (State::Hot, lit),
                            (State::Focused, lit),
                        ] {
                            let (field, k) = rows(&st, part, state, 0);
                            let (h, w) = (field.len() as i32, field[0].len() as i32);
                            for (y, row) in (0..).zip(&field) {
                                for (x, &p) in (0..).zip(row) {
                                    let ring = x.min(y).min(w - 1 - x).min(h - 1 - y) < width * k;
                                    let want = if ring { edge.argb() } else { face };
                                    assert_eq!(
                                        p, want,
                                        "{what} {part:?} {state:?}: the field at ({x}, {y})"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_search_clear_button_draws_only_scheme_colours_and_each_state_differs() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let st = style(look, c, d);
                    let what = format!("{look:?} {} @{d}", c.name());
                    let frames = crate::glass::navrow::CLEAR_STATES
                        .map(|state| (state, rows(&st, Part::SearchClear, state, 0).0));
                    for (state, px) in &frames {
                        let pairs: &[(Color, Color)] = match state {
                            State::Hot => &[(cs.window, cs.window_text), (cs.window, cs.hilight)],
                            State::Pressed => &[(cs.hilight, cs.hilight_text)],
                            _ => &[(cs.window_text, cs.window_text)],
                        };
                        let stray = (px.iter().flatten())
                            .find(|&&p| !pairs.iter().any(|&(a, b)| between(p, a, b)));
                        assert!(
                            stray.is_none(),
                            "{what} {state:?}: the clear button keeps to the scheme, {stray:08x?}"
                        );
                    }
                    for (i, (a, pa)) in frames.iter().enumerate() {
                        for (b, pb) in &frames[i + 1..] {
                            assert_ne!(pa, pb, "{what}: {a:?} and {b:?} differ");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_start_panels_glyphs_and_rules_are_solid_in_the_text_colour() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let st = style(look, c, d);
                    let what = format!("{look:?} {} @{d}", c.name());
                    for part in [
                        Part::StartMagnifier,
                        Part::StartClear,
                        Part::StartTriangleRight,
                        Part::StartTriangleLeft,
                        Part::StartRowArrow,
                    ] {
                        let ink = cs.window_text;
                        let px = frame(&st, part, State::Normal);
                        let stray = px.iter().find(|&&p| !between(p, ink, ink));
                        assert!(
                            stray.is_none(),
                            "{what} {part:?}: every pixel is the text colour, {stray:08x?}"
                        );
                        let solid = px.iter().any(|&p| p == ink.argb());
                        assert!(solid, "{what} {part:?}: the glyph is opaque at its core");
                    }
                    for (part, ink) in [
                        (Part::StartRuleRight, cs.button_text),
                        (Part::StartRuleLeft, cs.window_text),
                        (Part::StartJumpRule, cs.window_text),
                        (Part::StartSearchRule, cs.window_text),
                    ] {
                        let (rule, _) = rows(&st, part, State::Normal, 0);
                        assert!(
                            rule[0].iter().all(|&p| p == ink.argb()),
                            "{what} {part:?}: the top row is the text colour, {:08x?}",
                            rule[0]
                        );
                        let below = rule[1..].iter().flatten().all(|&p| p == 0);
                        assert!(below, "{what} {part:?}: nothing under the line");
                    }
                }
            }
        }
    }

    /// How far opaque `px` lies from `ground` toward `ink`, along the channel they differ most in.
    fn toward(px: u32, ground: Color, ink: Color) -> f32 {
        let ch = |v: u32, sh: u32| ((v >> sh) & 0xFF) as f32;
        let (g, i) = (ground.argb(), ink.argb());
        let span = |sh: u32| ch(i, sh) - ch(g, sh);
        let sh = ([16, 8, 0].into_iter())
            .max_by(|&a, &b| span(a).abs().total_cmp(&span(b).abs()))
            .unwrap();
        (ch(px, sh) - ch(g, sh)) / span(sh)
    }

    #[test]
    fn a_greyed_part_keeps_its_resting_shape_in_the_greyed_text_colour() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let st = style(look, c, d);
                    for part in [
                        Part::EditBorder,
                        Part::SpinUp,
                        Part::SpinDown,
                        Part::PictureStep,
                        Part::RibbonKeyTip,
                        Part::MenuRadioMark,
                        Part::SlideShow,
                    ] {
                        if part == Part::RibbonKeyTip && look == Style::Onyx {
                            continue; // Onyx draws no ribbon.
                        }
                        let what = format!("{look:?} {} @{d} {part:?}", c.name());
                        let Inks { ground, ink, .. } = inks(&cs, part, State::Normal);
                        let shares = |state: State, ink: Color| -> Vec<f32> {
                            (frame(&st, part, state).iter())
                                .map(|&p| match p >> 24 {
                                    0xFF => toward(p, ground, ink),
                                    _ => 0.0,
                                })
                                .collect()
                        };
                        let rest = shares(State::Normal, ink);
                        let greyed = shares(State::Disabled, cs.gray_text);
                        assert!(
                            rest.iter().any(|&t| t >= 0.75),
                            "{what}: the resting frame is inked"
                        );
                        // An edge pixel near the cut may fall either side of it.
                        let off = (rest.iter().zip(&greyed))
                            .position(|(&a, &b)| (a >= 0.75 && b < 0.5) || (b >= 0.75 && a < 0.5));
                        assert!(
                            off.is_none(),
                            "{what}: greyed, the resting outline and glyph in the greyed text, \
                             apart at pixel {off:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_hot_menu_item_and_a_lit_or_open_menu_title_fill_with_the_highlight_under_its_text() {
        let lit = [
            (Part::MenuItem, State::Hot),
            (Part::MenuBarItem, State::Hot),
            (Part::MenuBarItem, State::Pressed),
        ];
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let st = style(look, c, d);
                    for (part, state) in lit {
                        let what = format!("{look:?} {} {part:?} {state:?} @{d}", c.name());
                        let mut canvas = Canvas::new(48 * d as u32, 20 * d as u32);
                        let r = crate::raster::Rect::new(0, 0, 48 * d, 20 * d);
                        st.draw(&mut canvas, r, part, state, d);
                        let off = canvas.pixels.iter().filter(|&&p| p != cs.hilight.argb());
                        assert_eq!(off.count(), 0, "{what}: the whole row is the highlight");
                        assert_eq!(
                            st.text_color(part, state),
                            Some(cs.hilight_text),
                            "{what}: its text is the highlight text"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_selected_item_fills_with_the_highlight_under_the_highlight_text() {
        use crate::interface::Interface;
        use crate::interfaces::theme_with;
        let r = crate::raster::Rect::new(0, 0, 40, 16);
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                let what = format!("{look:?} {}", c.name());
                let s = Settings {
                    style: look,
                    contrast: Some(c),
                    ..Settings::default()
                };
                let theme = theme_with(Interface::Glass, Default::default(), false, &s);
                let mut canvas = Canvas::new(40, 16);
                let ink = crate::controls::tilelist::draw_ground(
                    &mut canvas,
                    &theme.paint(),
                    r,
                    true,
                    false,
                );
                assert_eq!(
                    ink, cs.hilight_text,
                    "{what}: the text is the highlight text"
                );
                assert_eq!(
                    canvas.get(20, 8),
                    cs.hilight.argb(),
                    "{what}: the selection is the highlight"
                );
            }
        }
    }

    #[test]
    fn a_focused_tab_shows_its_dots_in_the_text_colour() {
        use crate::look::{Backdrop, Look, Paint};
        use crate::raster::Rect;
        crate::pins::fonts();
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let lk = Look::Styled(style(look, c, d));
                    let p = Paint {
                        cs: &cs,
                        look: &lk,
                        s: d,
                        back: Backdrop::Face,
                        active: true,
                        access_keys: false,
                        maximized: false,
                        text: crate::theme::TextUnits::ONE,
                    };
                    let (tab, page) = (Rect::new(2, 2, 60, 21), Rect::new(0, 23, 80, 20));
                    let mut plain = Canvas::new(80 * d as u32, 43 * d as u32);
                    crate::look::widgets::draw_tab(
                        &mut plain,
                        &text,
                        &p,
                        tab.scaled(d),
                        "",
                        true,
                        false,
                        true,
                        page.scaled(d),
                        11,
                    );
                    let mut focused = plain.clone();
                    let ring = crate::controls::tabstrip::focus_ring(tab).scaled(d);
                    crate::look::widgets::draw_tab_focus(&mut focused, &p, ring);
                    let what = format!("{look:?} {} @{d}", c.name());
                    let changed: Vec<u32> = (plain.pixels.iter().zip(&focused.pixels))
                        .filter(|(a, b)| a != b)
                        .map(|(_, &b)| b)
                        .collect();
                    assert!(
                        changed.iter().all(|&p| p == cs.button_text.argb()),
                        "{what}: every dot is the text colour, {changed:08x?}"
                    );
                    let y = ring.y + d / 2;
                    let dots = (ring.x..ring.right())
                        .filter(|&x| focused.get(x, y) == cs.button_text.argb())
                        .count();
                    assert!(
                        dots as i32 * 3 > ring.width,
                        "{what}: the ring's top row holds {dots} dots of {}",
                        ring.width
                    );
                }
            }
        }
    }

    #[test]
    fn the_open_tab_keeps_the_rest_inks_apart_from_a_hovered_one() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let st = style(look, c, d);
                    let what = format!("{look:?} {} @{d}", c.name());
                    let (open, hot) = (
                        frame(&st, Part::TabItem, State::Checked),
                        frame(&st, Part::TabItem, State::Hot),
                    );
                    // White's highlight is its text colour, so its tabs differ only in shape.
                    if c != Contrast::White {
                        assert_ne!(open, hot, "{what}: the open tab is not the hovered one");
                    }
                    let (open, _) = rows(&st, Part::TabItem, State::Checked, 0);
                    let mid = open[0].len() / 2;
                    assert!(
                        open.iter().any(|row| row[mid] == cs.button_text.argb()),
                        "{what}: the open tab's outline is in the text colour"
                    );
                    if cs.hilight != cs.button_text {
                        assert!(
                            !open.iter().flatten().any(|&p| p == cs.hilight.argb()),
                            "{what}: the open tab has no highlight"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_held_push_buttons_label_or_glyph_is_in_the_highlight_text() {
        use crate::controls::combo;
        use crate::controls::commandbar::{self, Commandbar, Hit, Item};
        use crate::look::widgets::{
            CalcKey, draw_button, draw_calc_key, draw_glyph_button, draw_media_button, header,
            toolbar,
        };
        use crate::look::{Backdrop, Look, Paint};
        use crate::pointer::Interaction;
        use crate::raster::Rect;
        use crate::textedit::Caret;
        crate::pins::fonts();
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        let (w, h) = (120, 30);
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                let lk = Look::Styled(style(look, c, 1));
                let p = Paint {
                    cs: &cs,
                    look: &lk,
                    s: 1,
                    back: Backdrop::Face,
                    active: true,
                    access_keys: false,
                    maximized: false,
                    text: crate::theme::TextUnits::ONE,
                };
                let r = Rect::new(0, 0, 75, 23);
                let held = Interaction::Pressed;
                let draw = |what: &dyn Fn(&mut Canvas, &str)| {
                    let [mut bare, mut labelled] = [Canvas::new(w, h), Canvas::new(w, h)];
                    what(&mut bare, "");
                    what(&mut labelled, "Held");
                    (bare.pixels, labelled.pixels)
                };
                let command = |c: &mut Canvas, label: &str| {
                    let bar = Commandbar {
                        left: vec![Item::new(label, 0)],
                        pressed: Some(Hit::Item(0)),
                        ..Commandbar::default()
                    };
                    let cm = crate::metrics::ControlMetrics::CLASSIC;
                    let at = Rect::new(0, 0, w as i32, commandbar::height(&cm));
                    let l = commandbar::layout(&bar, at, &text, 11, &cm);
                    commandbar::draw(c, &text, &p, &bar, &l, 11);
                };
                let list = |c: &mut Canvas, label: &str| {
                    let mut combo = combo::Combo::new(&[label], 0, 4);
                    combo.open = Some(0);
                    let cm = crate::metrics::ControlMetrics::CLASSIC;
                    let lay = combo::layout(&combo, Rect::new(0, 0, w as i32, 21), &cm);
                    let (caret, lit) = (Caret::Unfocused, combo::ComboLit::IDLE);
                    combo::draw(c, &text, &p, &combo, &lay, false, false, caret, lit, 11);
                };
                let sorted = |asc: bool| {
                    move |c: &mut Canvas, l: &str| {
                        header::draw_item(c, &p, r, held, true);
                        if !l.is_empty() {
                            header::draw_sort_arrow(c, &p, 30, r, asc, held);
                        }
                    }
                };
                let drawn: [(&str, _); 10] = [
                    (
                        "label",
                        draw(&|c, l| draw_button(c, &text, &p, r, l, false, held, true, false, 11)),
                    ),
                    (
                        "media glyph",
                        draw(&|c, l| {
                            if !l.is_empty() {
                                let g = crate::media::MediaGlyph::Play;
                                draw_media_button(c, &text, &p, r, g, true, held, false, 11)
                            } else {
                                draw_button(c, &text, &p, r, "", false, held, true, false, 11)
                            }
                        }),
                    ),
                    (
                        "glyph",
                        draw(&|c, l| {
                            if !l.is_empty() {
                                let g = (crate::shape::Glyph::Tick, 9);
                                draw_glyph_button(c, &text, &p, r, g, true, held, false, 11)
                            } else {
                                draw_button(c, &text, &p, r, "", false, held, true, false, 11)
                            }
                        }),
                    ),
                    (
                        "calculator key",
                        draw(&|c, l| {
                            let key = CalcKey::Digit;
                            draw_calc_key(c, &text, &p, r, l, key, false, held, true, false, 11)
                        }),
                    ),
                    (
                        "toolbar label",
                        draw(&|c, l| {
                            toolbar::draw_button(c, &p, r, None, State::Pressed);
                            toolbar::draw_label(c, &text, &p, r, l, State::Pressed, 11);
                        }),
                    ),
                    ("command label", draw(&command)),
                    ("drop-down list's pick", draw(&list)),
                    (
                        "header title",
                        draw(&|c, l| {
                            let t = header::draw_item(c, &p, r, held, false);
                            let ink = header::title_ink(&p, held);
                            text.draw(c, t, l, false, ink, crate::text::Align::Left, 11);
                        }),
                    ),
                    ("rising sort arrow", draw(&sorted(true))),
                    ("falling sort arrow", draw(&sorted(false))),
                ];
                for (what, (bare, px)) in drawn {
                    let inked = (px.iter().zip(&bare))
                        .filter(|&(a, b)| *a == cs.hilight_text.argb() && a != b)
                        .count();
                    let rest = (px.iter().zip(&bare))
                        .filter(|&(a, b)| *a == cs.button_text.argb() && a != b)
                        .count();
                    let arrow = what.ends_with("sort arrow");
                    let what = format!("{look:?} {}: the {what}", c.name());
                    assert!(inked >= 6, "{what} is in the highlight text, {inked} px");
                    if arrow && cs.button_text != cs.hilight_text {
                        assert_eq!(rest, 0, "{what} has no pixel in the button text");
                    }
                }
            }
        }
    }

    #[test]
    fn curved_edges_stay_smooth_at_scale_2() {
        let st = style(Style::Glass, Contrast::Black, 2);
        let img = st.part(Part::Caption).unwrap();
        let partial = (img.atlas.pixels.iter()).filter(|p| (1..0xFF).contains(&(*p >> 24)));
        assert!(
            partial.count() > 0,
            "the caption's rounded corners keep their edge"
        );
    }

    #[test]
    fn the_frame_button_and_taskbar_keep_their_pixels_in_each_scheme() {
        let mut got = Vec::new();
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                for d in [1, 2] {
                    let st = style(look, c, d);
                    for part in [
                        Part::Caption,
                        Part::FrameLeft,
                        Part::CaptionGroup,
                        Part::MaxCaptionGroup,
                        Part::CloseButton,
                        Part::MinCloseGroup,
                        Part::StartShutdown,
                        Part::StartShutdownArrow,
                        Part::StartButton,
                        Part::StartAbove,
                        Part::StartDisc,
                        Part::StartHotRight,
                        Part::PushButton,
                        Part::ScrollArrowUp,
                        Part::ScrollArrowDown,
                        Part::ScrollArrowLeft,
                        Part::ScrollArrowRight,
                        Part::SpinUp,
                        Part::SpinDown,
                        Part::ComboList,
                        Part::ComboDrop,
                        Part::CalcDigit,
                        Part::CalcOperator,
                        Part::CalcMemory,
                        Part::ToolbarButton,
                        Part::ToolbarDrop,
                        Part::CommandButton,
                        Part::HeaderItem,
                        Part::TabItem,
                        Part::BalloonClose,
                        Part::Taskbar,
                        Part::TaskButton,
                        Part::TaskStack,
                        Part::TaskLabel,
                        Part::TaskLabelEdge,
                        Part::PagerTile,
                        Part::CommandBar,
                        Part::NavBack,
                        Part::NavForward,
                        Part::NavPill,
                        Part::NavRecent,
                        Part::SearchField,
                        Part::SearchClear,
                    ] {
                        let Some(img) = st.part(part) else {
                            assert!(
                                look == Style::Onyx
                                    && matches!(part, Part::TaskLabel | Part::TaskLabelEdge),
                                "{look:?} draws {part:?}"
                            );
                            continue;
                        };
                        let key = format!("{look:?} {} {part:?} @{d}", c.name());
                        got.push((key, crate::pins::fnv(&img.atlas)));
                    }
                    let small = small_bar(look, c, d);
                    for part in [Part::StartButton, Part::StartAbove] {
                        let img = small.part(part).expect("the small bar draws its orb");
                        let key = format!("{look:?} {} small {part:?} @{d}", c.name());
                        got.push((key, crate::pins::fnv(&img.atlas)));
                    }
                }
            }
        }
        crate::pins::check("glass/contrast", &got);
    }

    fn small_bar(look: Style, c: Contrast, d: i32) -> Arc<crate::style::Style> {
        crate::glass::small_bar_style(&Settings {
            style: look,
            contrast: Some(c),
            ..Settings::default()
        })
        .at_scale(d)
    }

    #[test]
    fn the_small_bars_glass_orb_is_flat_above_the_bar() {
        for c in Contrast::ALL {
            let cs = c.colors();
            for d in [1, 2] {
                let st = small_bar(Style::Glass, c, d);
                let k = st.part(Part::StartAbove).unwrap().scale;
                let px = |state, y: i32| {
                    rows(&st, Part::StartAbove, state, 0).0[y as usize][27 * k as usize]
                };
                // The disc's top row is 5 rows over the bar, 8 rows into the 13 above it.
                let top = 8 * k;
                let what = format!("{} @{d}", c.name());
                assert_eq!(
                    px(State::Normal, top + k - 1),
                    cs.button_text.argb(),
                    "{what}: the outline"
                );
                assert_eq!(
                    px(State::Hot, top + k),
                    cs.hilight.argb(),
                    "{what}: lit, the ring"
                );
                assert_eq!(
                    px(State::Pressed, 12 * k),
                    cs.hilight.argb(),
                    "{what}: held"
                );
                assert_eq!(px(State::Normal, top - 1), 0, "{what}: clear over the disc");
            }
        }
    }

    /// A greyed ticked box's tick (or a greyed picked radio's dot, for `Part::Radio`) against the
    /// same control unticked: its most distinct pixel.
    fn greyed_mark_contrast(st: &crate::style::Style, part: Part, d: i32) -> f64 {
        use crate::style::Check;
        let box_at = |check| {
            let mut c = Canvas::with_scale(13, 13, d);
            let r = c.bounds();
            st.draw_check(&mut c, r, part, check, State::Disabled, 1);
            c
        };
        let (on, off) = (box_at(Check::Checked), box_at(Check::Unchecked));
        let solid = |p: u32| Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8);
        (on.pixels.iter().zip(&off.pixels))
            .filter(|(a, b)| a != b && *a >> 24 == 0xFF && *b >> 24 == 0xFF)
            .map(|(&a, &b)| solid(a).contrast(solid(b)))
            .fold(1.0, f64::max)
    }

    #[test]
    fn a_greyed_ticked_box_shows_its_tick_at_3_to_1_on_its_well() {
        crate::pins::fonts();
        let mut got = Vec::new();
        let mut faint = Vec::new();
        for look in [Style::Glass, Style::Onyx] {
            let schemes = Contrast::ALL.map(|c| (c.name(), Some(c), super::super::Mode::Light));
            let modes = [
                ("light", None, super::super::Mode::Light),
                ("dark", None, super::super::Mode::Dark),
            ];
            for (name, contrast, mode) in schemes.into_iter().chain(modes) {
                for d in [1, 2] {
                    let st = crate::glass::style(&Settings {
                        style: look,
                        contrast,
                        mode,
                        ..Settings::default()
                    })
                    .at_scale(d);
                    let ratio = greyed_mark_contrast(&st, Part::CheckBox, d);
                    if ratio < 3.0 {
                        faint.push(format!("{look:?} {name} @{d}: {ratio:.2}"));
                    }
                    if contrast.is_some() && look == Style::Glass {
                        let img = st.part(Part::CheckBox).expect("the part is drawn");
                        got.push((
                            format!("{look:?} {name} @{d}"),
                            crate::pins::fnv(&img.atlas),
                        ));
                    }
                }
            }
        }
        assert!(
            faint.is_empty(),
            "a greyed tick reads at 3:1 on its well: {faint:#?}"
        );
        crate::pins::check("glass/contrast_check_box", &got);
    }

    /// A list's frame and a picture's well are a 1 px line in the window text colour, clear inside.
    #[test]
    fn list_frames_and_wells_are_a_line_in_the_window_text() {
        let mut got = Vec::new();
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let edge = c.colors().window_text.argb();
                for d in [1, 2] {
                    let st = style(look, c, d);
                    for part in [Part::ListBorder, Part::WellFrame] {
                        let what = format!("{look:?} {} {part:?} @{d}", c.name());
                        let (frame, k) = rows(&st, part, State::Normal, 0);
                        let (h, w) = (frame.len() as i32, frame[0].len() as i32);
                        for (y, row) in (0..).zip(&frame) {
                            for (x, &p) in (0..).zip(row) {
                                let line = x.min(y).min(w - 1 - x).min(h - 1 - y) < k;
                                let want = if line { edge } else { 0 };
                                assert_eq!(p, want, "{what}: the frame at ({x}, {y})");
                            }
                        }
                        let img = st.part(part).expect("the part is drawn");
                        got.push((what, crate::pins::fnv(&img.atlas)));
                    }
                }
            }
        }
        crate::pins::check("glass/contrast_list_frame", &got);
    }

    /// A scroll track, at rest and held, has a 1 px line in the window text colour down each long
    /// edge, a greyed one in the greyed text colour, and the face between them.
    #[test]
    fn a_scroll_track_has_a_line_in_its_text_colour_down_each_long_edge() {
        let mut got = Vec::new();
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                let face = cs.button_face.argb();
                for d in [1, 2] {
                    let st = style(look, c, d);
                    for (part, lying) in [(Part::ScrollTrackV, false), (Part::ScrollTrackH, true)] {
                        for (state, edge) in [
                            (State::Normal, cs.window_text.argb()),
                            (State::Pressed, cs.window_text.argb()),
                            (State::Disabled, cs.gray_text.argb()),
                        ] {
                            let what = format!("{look:?} {} {part:?} {state:?} @{d}", c.name());
                            let (frame, k) = rows(&st, part, state, 0);
                            let (h, w) = (frame.len() as i32, frame[0].len() as i32);
                            for (y, row) in (0..).zip(&frame) {
                                for (x, &p) in (0..).zip(row) {
                                    let (at, across) = if lying { (y, h) } else { (x, w) };
                                    let line = at < k || at >= across - k;
                                    let want = if line { edge } else { face };
                                    assert_eq!(p, want, "{what}: the track at ({x}, {y})");
                                }
                            }
                        }
                        let img = st.part(part).expect("the part is drawn");
                        got.push((
                            format!("{look:?} {} {part:?} @{d}", c.name()),
                            crate::pins::fnv(&img.atlas),
                        ));
                    }
                }
            }
        }
        crate::pins::check("glass/contrast_scroll_track", &got);
    }

    #[test]
    fn a_greyed_picked_radio_shows_its_dot_at_3_to_1_on_its_well() {
        let mut faint = Vec::new();
        for look in [Style::Glass, Style::Onyx] {
            let schemes = Contrast::ALL.map(|c| (c.name(), Some(c), super::super::Mode::Light));
            let modes = [
                ("light", None, super::super::Mode::Light),
                ("dark", None, super::super::Mode::Dark),
            ];
            for (name, contrast, mode) in schemes.into_iter().chain(modes) {
                for d in [1, 2] {
                    let st = crate::glass::style(&Settings {
                        style: look,
                        contrast,
                        mode,
                        ..Settings::default()
                    })
                    .at_scale(d);
                    let ratio = greyed_mark_contrast(&st, Part::Radio, d);
                    if ratio < 3.0 {
                        faint.push(format!("{look:?} {name} @{d}: {ratio:.2}"));
                    }
                }
            }
        }
        assert!(
            faint.is_empty(),
            "a greyed dot reads at 3:1 on its well: {faint:#?}"
        );
    }

    /// Under High Contrast, a switcher's boxes and titles in each look, scheme and scale.
    #[test]
    fn a_switchers_picked_box_hot_box_and_title_stand_out_on_its_panel() {
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let st = style(look, c, d);
                    let what = format!("{look:?} {} @{d}", c.name());
                    let title = super::super::switcher::title_ink(&st);
                    assert!(title.contrast(cs.button_face) >= 7.0, "{what}: the title");
                    // The line's rows and columns from the middle of the left side inwards.
                    let across = |part| {
                        let mut cv = Canvas::with_scale(144, 85, d);
                        let r = cv.bounds();
                        cv.fill_rect(r, cs.button_face);
                        st.draw(&mut cv, r, part, State::Normal, 1);
                        let row = 40 * d as usize * 144 * d as usize;
                        (0..6 * d as usize)
                            .step_by(d as usize)
                            .map(|x| cv.pixels[row + x])
                            .collect::<Vec<_>>()
                    };
                    let (text, lit, face) = (
                        cs.button_text.argb(),
                        cs.hilight.argb(),
                        cs.button_face.argb(),
                    );
                    assert_eq!(
                        across(Part::SwitcherSelect),
                        [text, lit, lit, lit, face, face],
                        "{what}: the picked box"
                    );
                    assert_eq!(
                        across(Part::SwitcherHot),
                        [text, face, face, face, face, face],
                        "{what}: the hot box"
                    );
                }
            }
        }
    }

    /// Whether `px` is `c` but for rounding or a sliver of an edge.
    fn near(px: u32, c: Color) -> bool {
        let of = |k: u32| (px >> k) as u8;
        px >> 24 == 0xFF && Color::rgb(of(16), of(8), of(0)).contrast(c) < 1.1
    }

    #[test]
    fn a_picked_radio_keeps_the_ring_of_an_unpicked_one_round_its_dot_at_every_size() {
        use crate::style::Check;
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                for d in [1, 2] {
                    let st = style(look, c, d);
                    for side in [12, 13, 16, 18, 20, 24, 26] {
                        let grown = st.at_choice_side(side).unwrap_or_else(|| st.clone());
                        for state in crate::style::CHECK_STATES {
                            let what = format!("{look:?} {} @{d} {side} {state:?}", c.name());
                            let inks = inks(&c.colors(), Part::Radio, state);
                            let row = |check| {
                                let mut cv = Canvas::with_scale(side as u32, side as u32, d);
                                let r = cv.bounds();
                                cv.fill_rect(r, c.colors().button_face);
                                grown.draw_check(&mut cv, r, Part::Radio, check, state, 1);
                                let n = (side * d) as usize;
                                cv.pixels[n / 2 * n..][..n].to_vec()
                            };
                            let (on, off) = (row(Check::Checked), row(Check::Unchecked));
                            let quarter = on.len() / 5;
                            assert_eq!(on[..quarter], off[..quarter], "{what}: the ring");
                            let ring = on[..quarter].iter().any(|&px| near(px, inks.ink));
                            assert!(ring, "{what}: solid");
                            assert_eq!(on[on.len() / 2], inks.ink.argb(), "{what}: the dot");
                            assert_eq!(off[on.len() / 2], inks.ground.argb(), "{what}: none");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_ticked_box_keeps_the_border_of_an_unticked_one_at_every_size() {
        use crate::style::Check;
        let mut lost = Vec::new();
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                for (d, side) in [1, 2]
                    .iter()
                    .flat_map(|&d| [13, 16, 20, 26].map(|s| (d, s)))
                {
                    let st = style(look, c, d);
                    let grown = st.at_choice_side(side).unwrap_or(st);
                    for state in crate::style::CHECK_STATES {
                        let edge = |check| {
                            let mut cv = Canvas::with_scale(side as u32, side as u32, d);
                            let r = cv.bounds();
                            grown.draw_check(&mut cv, r, Part::CheckBox, check, state, 1);
                            cv.pixels[..(side * d) as usize].to_vec()
                        };
                        let off = edge(Check::Unchecked);
                        let ink = inks(&c.colors(), Part::CheckBox, state).ink;
                        let same = [Check::Checked, Check::Mixed].map(|k| edge(k) == off);
                        if same != [true; 2] || !near(off[off.len() / 2], ink) {
                            lost.push(format!("{look:?} {} @{d} {side} {state:?}", c.name()));
                        }
                    }
                }
            }
        }
        assert!(lost.is_empty(), "the top border: {lost:#?}");
    }

    #[test]
    fn a_greyed_radio_and_check_box_show_every_side_at_3_to_1_on_the_face() {
        use crate::style::Check;
        let mut faint = Vec::new();
        for look in [Style::Glass, Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                for d in [1, 2] {
                    let st = crate::glass::style(&Settings {
                        style: look,
                        contrast: Some(c),
                        ..Settings::default()
                    })
                    .at_scale(d);
                    for part in [Part::Radio, Part::CheckBox] {
                        let mut cv = Canvas::with_scale(13, 13, d);
                        let r = cv.bounds();
                        cv.fill_rect(r, cs.button_face);
                        st.draw_check(&mut cv, r, part, Check::Unchecked, State::Disabled, 1);
                        let (n, mid) = (13 * d as usize, 13 * d as usize / 2);
                        let at = |x: usize, y: usize| {
                            let p = cv.pixels[y * n + x];
                            Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8)
                                .contrast(cs.button_face)
                        };
                        let band = 2 * d as usize;
                        let sides = [
                            (0..band).map(|y| at(mid, y)).fold(1.0, f64::max),
                            (n - band..n).map(|y| at(mid, y)).fold(1.0, f64::max),
                            (0..band).map(|x| at(x, mid)).fold(1.0, f64::max),
                            (n - band..n).map(|x| at(x, mid)).fold(1.0, f64::max),
                        ];
                        let ratio = sides.into_iter().fold(f64::INFINITY, f64::min);
                        if ratio < 3.0 {
                            faint.push(format!("{look:?} {} {part:?} @{d}: {ratio:.2}", c.name()));
                        }
                    }
                }
            }
        }
        assert!(
            faint.is_empty(),
            "a greyed radio's circle and check box's border read at 3:1 on the face: {faint:#?}"
        );
    }
}
