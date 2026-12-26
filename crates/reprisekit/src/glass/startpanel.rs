//! Reprise Glass's Start panel. [`parts`] makes the `Part::Start*` parts, with those of
//! [`super::startparts`] and [`super::onyxstart`]; [`draw`] lays them out per
//! `crate::startpanel::layout`.

use super::glyph;
use super::panel::{Corners, Panel};
use super::tint::{Recolour, Surface};
use super::{Settings, caption_text};
use crate::raster::{Canvas, Insets, Rect, over_round};
use crate::startpanel::layout::{self, Layout};
use crate::startpanel::search::{self, PaneInks, ink};
pub use crate::startpanel::search::{
    HEADER_PX, INK_CUE, INK_GREYED, INK_GROUP, INK_HEADER, INK_JUMP, INK_PROGRAM, INK_STRONG,
    TEXT_PX,
};
use crate::startpanel::{
    Mode, PROGRAM_ICON, SMALL_ICON, Shape, Spot, StartPanel, TreeRow, all_programs, back,
    no_results, see_more,
};
use crate::style::{Part, PartImage, State, Style};
use crate::text::TextRenderer;
use crate::theme::{Color, FontConfig};
use std::sync::Arc;

pub const PANEL_CORNER: &[i32] = &[5, 3, 2, 1, 1];

pub fn font() -> FontConfig {
    caption_text([Color::rgb(0, 0, 0); 2]).font()
}

pub const INK_RIGHT: u32 = 0xFFFFFF;

/// Dimmer than the pane's text, still 4.7:1.
const DARK_GREYED: Color = Color::rgb(0xA0, 0xA0, 0xA0);

pub fn pane_inks(mode: super::Mode) -> PaneInks {
    match mode {
        super::Mode::Light => PaneInks::LIGHT,
        super::Mode::Dark => PaneInks {
            strong: super::DARK_TEXT,
            program: super::DARK_TEXT,
            jump: super::DARK_TEXT,
            cue: DARK_GREYED,
            greyed: DARK_GREYED,
            ..PaneInks::LIGHT.map(super::dark::remap_color)
        },
    }
}

pub const SHEEN_ROWS: i32 = 48;

const PANEL_EDGE: i32 = PANEL_CORNER[0] + 1;

/// The share of what the plain glass lets through that black covers, so the panel stays translucent
/// however dense the plain glass.
pub const DENSITY: f64 = 0.51;

pub(crate) const PANEL: Panel = Panel {
    corners: Corners::Cut { rows: PANEL_CORNER, bottom: false },
    lines: (1.0, 1.0),
    sheen_rows: SHEEN_ROWS,
    ends: None,
    deepen: 0.0,
    density: DENSITY,
    shadow: None,
};

/// The right column's: the least that large text and interface parts take.
pub const INK_CONTRAST: f64 = 3.0;

fn glass_px(s: &Settings) -> u32 {
    Recolour::new(s, Surface::Active).finish(PANEL.glass(s, 0.0))
}

fn shown(px: u32) -> Color {
    let a = (px >> 24).max(1);
    let ch = |sh: u32| (((px >> sh) & 0xFF) * 255 / a).min(255) as u8;
    Color::rgb(ch(16), ch(8), ch(0))
}

pub fn glass_colour(s: &Settings) -> Color {
    shown(glass_px(s))
}

pub fn lit_colours(s: &Settings) -> Vec<Color> {
    let glass = glass_px(s);
    let lit = super::startparts::hot_right();
    let w = lit.width as i32;
    let rows = at::PLACE_BASE - 9..at::PLACE_BASE;
    rows.flat_map(|y| (at::PLACE_PEN..w - at::PLACE_PEN).map(move |x| (x, y)))
        .map(|(x, y)| shown(over_round(lit.get(x, y), glass)))
        .collect()
}

pub fn right_ink(s: &Settings) -> Color {
    let white = ink(INK_RIGHT);
    if s.style == super::Style::Onyx {
        return white;
    }
    let reads = |c: Color| c.contrast(white) >= INK_CONTRAST;
    if reads(glass_colour(s)) && lit_colours(s).into_iter().all(reads) {
        white
    } else {
        ink(INK_STRONG)
    }
}

fn panel(s: &Settings, d: i32) -> PartImage {
    let (w, h) = (2 * PANEL_EDGE + 1, 2 + SHEEN_ROWS + 1 + 2);
    PartImage::new(super::panel::draw(&PANEL, s, w, h, d), &[State::Normal], d).sizing(Insets::new(
        PANEL_EDGE,
        h - 3,
        PANEL_EDGE,
        2,
    ))
}

/// What [`parts`] paints.
pub(crate) const PARTS: [Part; 25] = [
    Part::StartPanel,
    Part::StartPane,
    Part::StartJumpPane,
    Part::StartHotLeft,
    Part::StartNewPin,
    Part::StartHotAll,
    Part::StartHotSplit,
    Part::StartHotJump,
    Part::StartLitResult,
    Part::StartHotRight,
    Part::StartRuleLeft,
    Part::StartRuleRight,
    Part::StartJumpRule,
    Part::StartSearchRule,
    Part::StartShutdown,
    Part::StartShutdownArrow,
    Part::StartShutdownLight,
    Part::StartShutdownArrowLight,
    Part::StartSearchField,
    Part::StartMagnifier,
    Part::StartClear,
    Part::StartTriangleRight,
    Part::StartTriangleLeft,
    Part::StartRowArrow,
    Part::StartPictureFrame,
];

pub(crate) fn parts(s: &Settings, d: i32) -> Vec<(Part, PartImage)> {
    let mut parts = vec![(Part::StartPanel, panel(s, d))];
    parts.extend(super::startparts::parts(s, d));
    match s.style {
        super::Style::Glass => parts,
        super::Style::Onyx => super::onyxstart::parts(s, d, parts),
    }
}

mod at {
    #[cfg(test)]
    pub use crate::startpanel::search::at::*;
    pub const PROGRAM_BOX: (i32, i32) = (0, 1);
    pub const PROGRAM_BOX_H: i32 = 36;
    pub const PROGRAM_ICON: (i32, i32) = (2, 3);
    pub const PROGRAM_PEN: i32 = 40;
    pub const PROGRAM_BASE: i32 = 23;
    /// An Onyx pinned row's bold name and the grey line under it.
    pub const NAME_BASE: i32 = 16;
    pub const DETAIL_BASE: i32 = 31;
    pub const ROW_ARROW: (i32, i32) = (231, 15);
    pub const TRIANGLE: (i32, i32) = (8, 5);
    pub const SEE_MORE_GLYPH: (i32, i32) = (8, 5);
    pub const ALL_PEN: i32 = 38;
    pub const BACK_PEN: i32 = 39;
    pub const ALL_BASE: i32 = 16;
    pub const PLACE_PEN: i32 = 8;
    pub const PLACE_BASE: i32 = 21;
    pub const PLACE_ARROW: (i32, i32) = (125, 13);
    pub const SHUT_W: i32 = 71;
    pub const SHUT_BASE: i32 = 15;
    pub const PICTURE: (i32, i32) = (8, 6);
    pub const PICTURE_PX: i32 = 48;
    pub const JUMP_HEAD_BASE: i32 = 13;
    pub const JUMP_RULE_Y: i32 = 8;
    pub const JUMP_RULE_GAP: i32 = 4;
    pub const JUMP_RULE_PAST: i32 = 1;
    pub const JUMP_BOX: (i32, i32) = (0, 1);
    pub const JUMP_BOX_H: i32 = 20;
    pub const JUMP_ICON: (i32, i32) = (2, 3);
    pub const JUMP_PEN: i32 = 25;
    pub const JUMP_BASE: i32 = 15;
    pub const NONE_BASE: i32 = 31;
    pub const TREE_ICON: (i32, i32) = (1, 2);
    pub const TREE_PEN: i32 = 22;
    pub const TREE_BASE: i32 = 15;
}

/// The panel's frame and left pane on a clear canvas for one size, scale and style. Kept across
/// draws, it saves the two largest parts' blits.
#[derive(Default)]
pub struct Backing(Option<Backed>);

impl Backing {
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }
}

struct Backed {
    style: Arc<Style>,
    shape: Shape,
    panel: Rect,
    pane: Rect,
    canvas: Canvas,
}

fn backing_rects(l: &Layout) -> (Rect, Rect) {
    let o = l.canvas;
    let at = |r: Rect| Rect::new(r.x - o.x, r.y - o.y, r.width, r.height);
    (at(l.panel), at(l.pane.inset(-2 * l.scale.max(1))))
}

fn draw_frame(canvas: &mut Canvas, style: &Style, shape: Shape, panel: Rect, pane: Rect, s: i32) {
    match shape {
        Shape::Onyx if !style.high_contrast => {
            let see_through = style.glass.is_some_and(|g| g.see_through);
            super::onyxstart::panel(canvas, panel, s, see_through)
        }
        _ => style.draw(canvas, panel, Part::StartPanel, State::Normal, s),
    }
    style.draw(canvas, pane, Part::StartPane, State::Normal, s);
}

/// Onto a clear `canvas`, reusing `back` when it was drawn for this size and style.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    back: &mut Backing,
    canvas: &mut Canvas,
    style: &Arc<Style>,
    text: &TextRenderer,
    p: &StartPanel,
    l: &Layout,
    pressed: Option<Spot>,
    caret: bool,
) {
    let (panel, pane) = backing_rects(l);
    let fits = |b: &Backed| {
        Arc::ptr_eq(&b.style, style)
            && b.shape == p.shape
            && (b.panel, b.pane) == (panel, pane)
            && b.canvas.pixels.len() == canvas.pixels.len()
            && (b.canvas.width, b.canvas.height) == (canvas.width, canvas.height)
    };
    match &back.0 {
        Some(b) if fits(b) => canvas.pixels.copy_from_slice(&b.canvas.pixels),
        _ => {
            draw_frame(canvas, style, p.shape, panel, pane, l.scale.max(1));
            back.0 = Some(Backed {
                style: style.clone(),
                shape: p.shape,
                panel,
                pane,
                canvas: canvas.clone(),
            });
        }
    }
    draw_contents(canvas, style, text, p, l, pressed, caret);
}

fn draw_contents(
    canvas: &mut Canvas,
    style: &Arc<Style>,
    text: &TextRenderer,
    p: &StartPanel,
    l: &Layout,
    pressed: Option<Spot>,
    caret: bool,
) {
    let s = l.scale.max(1);
    let o = l.canvas;
    let at = |r: Rect| Rect::new(r.x - o.x, r.y - o.y, r.width, r.height);
    let g = search::Grow { s, u: p.text };
    let off = |r: Rect, (dx, dy): (i32, i32)| (r.x - o.x + g.len(dx), r.y - o.y + g.len(dy));
    // An arrow grows by whole steps with the text; its centre moves with the rest.
    let k = p.text.small();
    let arrows = match k {
        1 => style.clone(),
        k => style.at_scale(s * k),
    };
    let stepped = |r: Rect, (dx, dy): (i32, i32), (w, h): (i32, i32)| {
        (r.x - o.x + g.stepped(dx, w), r.y - o.y + g.stepped(dy, h))
    };
    let icon_at = |r: Rect, (dx, dy): (i32, i32), size: i32, c: &Canvas| {
        let (w, h) = (c.width as i32, c.height as i32);
        (r.x - o.x + g.centred(dx, size, w), r.y - o.y + g.centred(dy, size, h))
    };
    let glyph_at =
        |r: Rect, off: (i32, i32), part: Part| stepped(r, off, search::glyph_size(style, part));
    let mode = p.mode();
    let lit = p.lit();
    // High Contrast's pane is flat like the panel, so the glass button, which shows the pointer,
    // stands on both.
    let light = !style.high_contrast && matches!(mode, Mode::Jump(_) | Mode::Search);
    let mut d = Draw { canvas, style, arrows: &arrows, s, k };
    let size = g.px(TEXT_PX);
    let inks = style.pane_inks;
    let right = style.text_color(Part::StartPanel, State::Normal).unwrap_or(ink(INK_RIGHT));

    if let Some(j) = l.jump_pane {
        d.part(at(j), Part::StartJumpPane, State::Normal);
    }
    for &r in &l.rules {
        let part = if r.x >= l.pane.right() { Part::StartRuleRight } else { Part::StartRuleLeft };
        d.part(at(r), part, State::Normal);
    }

    let jump_row = match mode {
        Mode::Jump(i) => Some(i),
        _ => None,
    };
    let row_clip = |r: Rect| at(Rect::new(r.x, r.y, r.width - 2 * s, r.height));
    for &(spot, r) in &l.spots {
        match spot {
            Spot::Program(i) => {
                let Some(row) = p.program(i) else { continue };
                let (bx, by) = off(r, at::PROGRAM_BOX);
                let b = Rect::new(bx, by, r.width, g.len(at::PROGRAM_BOX_H));
                let is_lit = lit == Some(spot) || jump_row == Some(i);
                if is_lit {
                    d.part(b, Part::StartHotLeft, State::Normal);
                    if row.jump {
                        let x = b.x + g.len(layout::SPLIT_X - layout::shift(p));
                        d.part(
                            Rect::new(x, b.y, 3 * s, b.height),
                            Part::StartHotSplit,
                            State::Normal,
                        );
                    }
                } else if row.new_pin {
                    d.part(b, Part::StartNewPin, State::Normal);
                }
                if let Some(icon) = &row.icon {
                    let (x, y) = icon_at(r, at::PROGRAM_ICON, PROGRAM_ICON, icon);
                    d.icon((x, y), icon, inks.program);
                }
                let right = if row.jump {
                    g.len(layout::SPLIT_X - layout::shift(p))
                } else {
                    r.width - 4 * s
                };
                let clip = at(Rect::new(r.x, r.y, right, r.height));
                match row.detail.as_deref().filter(|_| p.shape == Shape::Onyx) {
                    Some(detail) => {
                        let (x, y) = off(r, (at::PROGRAM_PEN, at::NAME_BASE));
                        d.bold_line(text, x, y, clip, &row.name, inks.program, size);
                        let (x, y) = off(r, (at::PROGRAM_PEN, at::DETAIL_BASE));
                        d.line(text, x, y, clip, detail, inks.greyed, size);
                    }
                    None => {
                        let (x, y) = off(r, (at::PROGRAM_PEN, at::PROGRAM_BASE));
                        d.line(text, x, y, clip, &row.name, inks.program, size);
                    }
                }
                if row.jump {
                    let arrow = Part::StartRowArrow;
                    let (ax, ay) = at::ROW_ARROW;
                    let ax = ax - layout::shift(p);
                    d.glyph(glyph_at(r, (ax, ay), arrow), arrow);
                }
            }
            Spot::AllPrograms => {
                if lit == Some(spot) {
                    d.part(at(r), Part::StartHotAll, State::Normal);
                }
                let (label, pen, part) = if mode == Mode::Programs {
                    (&back(), at::BACK_PEN, Part::StartTriangleLeft)
                } else {
                    (&all_programs(), at::ALL_PEN, Part::StartTriangleRight)
                };
                d.glyph(glyph_at(r, at::TRIANGLE, part), part);
                let (x, y) = off(r, (pen, at::ALL_BASE));
                d.line(text, x, y, row_clip(r), label, inks.strong, size);
            }
            Spot::SeeMore => {
                if lit == Some(spot) {
                    d.part(at(r), Part::StartHotAll, State::Normal);
                }
                let part = Part::StartMagnifier;
                d.glyph(glyph_at(r, at::SEE_MORE_GLYPH, part), part);
                let (x, y) = off(r, (at::ALL_PEN, at::ALL_BASE));
                d.line(text, x, y, row_clip(r), &see_more(), inks.strong, size);
            }
            Spot::Tree(i) => {
                let Some(row) = p.tree.get(i) else { continue };
                if lit == Some(spot) {
                    d.part(at(r), Part::StartHotLeft, State::Normal);
                }
                let (name, icon, depth) = match row {
                    TreeRow::Folder { name, icon, .. } => (name, icon.as_ref(), 0),
                    TreeRow::App { name, icon, depth } => (name, icon.as_ref(), *depth as i32),
                };
                let indent = depth * crate::startpanel::layout::TREE_INDENT;
                if let Some(icon) = icon {
                    let off = (at::TREE_ICON.0 + indent, at::TREE_ICON.1);
                    let (x, y) = icon_at(r, off, SMALL_ICON, icon);
                    d.icon((x, y), icon, inks.strong);
                }
                let (x, y) = off(r, (at::TREE_PEN + indent, at::TREE_BASE));
                d.line(text, x, y, row_clip(r), name, inks.strong, size);
            }
            Spot::Result(gi, k) => {
                let Some(row) = p.results.get(gi).and_then(|grp| grp.rows.get(k)) else {
                    continue;
                };
                let lit = lit == Some(spot);
                let icon = row.icon.as_ref();
                let (name, detail) = (&row.name, &row.detail);
                search::result(d.canvas, style, text, at(r), icon, name, detail, lit, g);
            }
            Spot::Jump(k) => {
                let Some(row) = p.jump_row(k) else { continue };
                if lit == Some(spot) {
                    let (bx, by) = off(r, at::JUMP_BOX);
                    let b = Rect::new(bx, by, r.width, g.len(at::JUMP_BOX_H));
                    d.part(b, Part::StartHotJump, State::Normal);
                }
                if let Some(icon) = &row.icon {
                    let (x, y) = icon_at(r, at::JUMP_ICON, SMALL_ICON, icon);
                    d.icon((x, y), icon, inks.jump);
                }
                let (x, y) = off(r, (at::JUMP_PEN, at::JUMP_BASE));
                d.line(text, x, y, row_clip(r), &row.name, inks.jump, size);
            }
            Spot::Place(i) => {
                let Some(place) = p.places.get(i) else {
                    continue;
                };
                if lit == Some(spot) {
                    d.part(at(r), Part::StartHotRight, State::Normal);
                }
                let lift = layout::place_lift(p);
                let (x, y) = off(r, (at::PLACE_PEN, at::PLACE_BASE - lift));
                d.line(text, x, y, row_clip(r), &place.label, right, size);
                if place.submenu {
                    let size = (glyph::ARROW.w, glyph::ARROW.h);
                    let (ax, ay) = at::PLACE_ARROW;
                    let ax = ax - layout::narrow(p) - layout::place_inset(p);
                    d.inked(stepped(r, (ax, ay - lift), size), &glyph::ARROW, right);
                }
            }
            Spot::Search => {
                let cue = search::italic(&font());
                let focused = p.focus() == Spot::Search;
                search::field(
                    d.canvas,
                    style,
                    text,
                    &cue,
                    at(r),
                    p.edit(),
                    &p.first,
                    focused,
                    caret,
                    g,
                );
            }
            Spot::Shutdown if p.shape == Shape::Onyx => {
                let spots = [Spot::Shutdown, Spot::Lock, Spot::ShutdownArrow];
                let [Some(power), Some(lock), Some(arrow)] = spots.map(|k| l.rect(k).map(at))
                else {
                    continue;
                };
                let state = |k: Spot| match (pressed == Some(k), lit == Some(k)) {
                    (true, _) => State::Pressed,
                    (false, true) => State::Hot,
                    (false, false) => State::Normal,
                };
                let group = power.union(&arrow);
                let states = spots.map(state);
                let flat = (style.high_contrast)
                    .then(|| super::onyxstart::Flat::new(&style.colors, states));
                let cuts = [lock.x, arrow.x];
                super::onyxstart::buttons(d.canvas, group, cuts, states, s, s * k, flat.as_ref());
            }
            Spot::Shutdown => {
                // The pointer lights both halves; a key lights the half it stands on.
                let (button_lit, arrow_lit) = match lit {
                    Some(Spot::Shutdown | Spot::ShutdownArrow) if p.hot() == lit => (true, true),
                    Some(Spot::Shutdown) => (true, false),
                    Some(Spot::ShutdownArrow) => (false, true),
                    _ => (false, false),
                };
                let held = matches!(pressed, Some(Spot::Shutdown | Spot::ShutdownArrow));
                let state = |lit: bool| match (held, lit) {
                    (true, _) => State::Pressed,
                    (false, true) => State::Hot,
                    (false, false) => State::Normal,
                };
                let halves = [
                    (Some(at(r)), button_lit, Part::StartShutdown, Part::StartShutdownLight),
                    (
                        l.rect(Spot::ShutdownArrow).map(at),
                        arrow_lit,
                        Part::StartShutdownArrow,
                        Part::StartShutdownArrowLight,
                    ),
                ];
                for (half, lit, glass, plain) in halves {
                    let Some(half) = half else { continue };
                    // The light button has no pointer look, only the keys'.
                    match (light, lit && p.hot().is_none()) {
                        (false, _) => d.part(half, glass, state(lit)),
                        (true, true) => d.part(half, plain, State::Hot),
                        (true, false) => d.part(half, plain, State::Normal),
                    }
                }
                let label = p.power.label();
                let w = text.measure(&label, false, size);
                let x = r.x - o.x + (g.len(at::SHUT_W) - w) / 2;
                let y = r.y - o.y + g.len(at::SHUT_BASE);
                let color = if light { inks.strong } else { right };
                let color = (held.then(|| style.text_color(Part::StartShutdown, State::Pressed)))
                    .flatten()
                    .unwrap_or(color);
                d.line(text, x, y, at(r), &label, color, size);
            }
            Spot::Picture => {
                let place_picture =
                    p.picture().and_then(|i| p.places.get(i)).and_then(|pl| pl.picture.as_ref());
                // The frame keeps its size, so the picture keeps its place in it.
                let (px, py) = match p.shape {
                    Shape::Onyx => super::onyxstart::PICTURE_AT,
                    _ => at::PICTURE,
                };
                let (fx, fy) = (r.x - o.x + px * s, r.y - o.y + py * s);
                let pic = |c: &Canvas| {
                    let (x, y) = (fx, fy);
                    let half = |n: u32| (at::PICTURE_PX * s - n as i32) / 2;
                    (x + half(c.width), y + half(c.height))
                };
                match place_picture {
                    Some(c) => {
                        let (x, y) = pic(c);
                        d.canvas.blit_over(x, y, c);
                    }
                    None => {
                        d.part(at(r), Part::StartPictureFrame, State::Normal);
                        if let Some(c) = &p.user_picture {
                            // On white, so a see-through picture hides the panel's edge behind it.
                            let (x, y) = (fx, fy);
                            let side = at::PICTURE_PX * s;
                            d.canvas
                                .fill_rect(Rect::new(x, y, side, side), Color::rgb(255, 255, 255));
                            let (x, y) = pic(c);
                            d.canvas.blit_over(x, y, c);
                        }
                    }
                }
            }
            Spot::Clear | Spot::ShutdownArrow | Spot::Lock | Spot::LogOff => {}
        }
    }

    for &(gi, r) in &l.headers {
        let pane_clip = at(l.pane);
        match mode {
            Mode::Jump(_) => {
                let Some(section) = p.jump.get(gi) else {
                    continue;
                };
                let (x, y) = off(r, (0, at::JUMP_HEAD_BASE));
                let w = d.line(text, x, y, pane_clip, &section.title, inks.jump_title, size);
                let x0 = x + w + g.len(at::JUMP_RULE_GAP);
                let x1 = r.right() + g.len(at::JUMP_RULE_PAST) + s - o.x;
                let ry = r.y - o.y + g.len(at::JUMP_RULE_Y);
                d.part(Rect::new(x0, ry, x1 - x0, s), Part::StartJumpRule, State::Normal);
            }
            Mode::Search => {
                let Some(group) = p.results.get(gi) else {
                    continue;
                };
                search::header(d.canvas, style, text, at(r), pane_clip, &group.title, g);
            }
            _ => {}
        }
    }
    if p.no_match() {
        let w = text.measure(&no_results(), false, size);
        let pane = at(l.pane);
        let x = pane.x + (pane.width - w) / 2;
        let y = pane.y + g.len(at::NONE_BASE);
        d.line(text, x, y, pane, &no_results(), inks.greyed, size);
    }
}

struct Draw<'a> {
    canvas: &'a mut Canvas,
    style: &'a Style,
    arrows: &'a Style,
    s: i32,
    /// The arrows' whole multiple of their 100% size ([`crate::theme::TextUnits::small`]).
    k: i32,
}

impl Draw<'_> {
    fn part(&mut self, r: Rect, part: Part, state: State) {
        self.style.draw(self.canvas, r, part, state, self.s);
    }

    /// One too dark for a dark pane is drawn in the row's `ink`.
    fn icon(&mut self, at: (i32, i32), icon: &Canvas, ink: Color) {
        let shown = crate::icon::on_canvas(icon, self.canvas, at, ink, self.s);
        self.canvas.blit_over(at.0, at.1, &shown);
    }

    fn inked(&mut self, (x, y): (i32, i32), m: &glyph::Mark, color: Color) {
        let ink = crate::shape::premul(color, 0xFF);
        self.canvas.blit_over(x, y, &m.canvas(self.s * self.k, |_, _| ink));
    }

    fn glyph(&mut self, at: (i32, i32), part: Part) {
        search::glyph(self.canvas, self.arrows, at, part, self.s * self.k);
    }

    #[expect(clippy::too_many_arguments)]
    fn line(
        &mut self,
        face: &TextRenderer,
        x: i32,
        y: i32,
        clip: Rect,
        line: &str,
        color: Color,
        size: u32,
    ) -> i32 {
        search::line(self.canvas, face, x, y, clip, line, color, size)
    }

    #[expect(clippy::too_many_arguments)]
    fn bold_line(
        &mut self,
        face: &TextRenderer,
        x: i32,
        y: i32,
        clip: Rect,
        line: &str,
        color: Color,
        size: u32,
    ) {
        let shown = face.ellipsize(line, clip.right() - x, true, size);
        face.draw_run(self.canvas, x, y, clip, &shown, true, color, size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::contrast::Contrast;
    use crate::interface::Interface;
    use crate::interfaces;
    use crate::startpanel::layout::layout;
    use crate::startpanel::tests::section;
    use crate::startpanel::{PlaceRow, ProgramRow, ResultGroup, ResultRow};
    use crate::textedit::EditKey;

    fn prog(name: &str, jump: bool) -> ProgramRow {
        ProgramRow { detail: None, name: name.into(), icon: None, jump, new_pin: false }
    }

    fn row(name: &str) -> ResultRow {
        ResultRow { name: name.into(), ..ResultRow::default() }
    }

    fn sample(mode: Mode, hot: Option<Spot>) -> StartPanel {
        let mut p = StartPanel::new();
        p.pinned = vec![prog("Files", false), prog("Terminal", false)];
        p.frequent = (0..8).map(|k| prog(&format!("Program {k}"), k == 1)).collect();
        p.places = [
            "user",
            "Documents",
            "Pictures",
            "Music",
            "Recent Items",
            "Computer",
            "Control Panel",
            "Devices and Printers",
            "Default Programs",
            "Help and Support",
        ]
        .iter()
        .enumerate()
        .map(|(k, label)| PlaceRow {
            label: label.to_string(),
            picture: None,
            rule_before: k == 4 || k == 6,
            submenu: false,
            context: false,
        })
        .collect();
        p.jump = vec![section("Recent", &["notes.txt", "todo.txt"])];
        match mode {
            Mode::Search => {
                p.key(crate::keys::Key::Edit(EditKey::Insert("no".into())));
                p.set_results(vec![
                    ResultGroup {
                        title: "Programs (3)".into(),
                        rows: vec![row("Notepad"), row("Notes"), row("Nomad")],
                    },
                    ResultGroup { title: "Files (1)".into(), rows: vec![row("notes.txt")] },
                ]);
            }
            m => p.set_mode(m),
        }
        p.pointer(hot);
        p
    }

    struct Drawn {
        c: Canvas,
        l: Layout,
    }

    impl Drawn {
        fn at(&self, x: i32, y: i32) -> u32 {
            self.c.get(x - self.l.canvas.x, y - self.l.canvas.y)
        }
    }

    fn render(p: &StartPanel, pressed: Option<Spot>) -> Drawn {
        render_in(&Settings::default(), p, pressed)
    }

    fn render_in(s: &Settings, p: &StartPanel, pressed: Option<Spot>) -> Drawn {
        let style = super::super::style(s);
        let text = TextRenderer::load(&font());
        let l = layout(p);
        let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
        draw(&mut Default::default(), &mut c, &style, &text, p, &l, pressed, true);
        Drawn { c, l }
    }

    #[test]
    fn a_backed_draw_matches_a_fresh_one_and_a_new_style_draws_its_own_frame() {
        let text = TextRenderer::load(&font());
        let blue = super::super::style(&Settings::default());
        let red = super::super::style(&Settings {
            color: Color::rgb(201, 24, 15),
            intensity: 75,
            ..Settings::default()
        });
        let blank = |l: &Layout| Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
        let fresh = |style: &Arc<Style>, p: &StartPanel| {
            let l = layout(p);
            let mut c = blank(&l);
            draw(&mut Default::default(), &mut c, style, &text, p, &l, None, true);
            c.pixels
        };
        let backed = |back: &mut Backing, style: &Arc<Style>, p: &StartPanel| {
            let l = layout(p);
            let mut c = blank(&l);
            draw(back, &mut c, style, &text, p, &l, None, true);
            c.pixels
        };
        let (home, search) = (sample(Mode::Home, None), sample(Mode::Search, None));
        let jump = sample(Mode::Jump(1), Some(Spot::Jump(0)));
        let mut back = Backing::default();
        assert_eq!(backed(&mut back, &blue, &home), fresh(&blue, &home));
        assert!(back.0.is_some(), "the frame is kept");
        assert_eq!(backed(&mut back, &blue, &search), fresh(&blue, &search));
        assert_eq!(backed(&mut back, &blue, &jump), fresh(&blue, &jump));
        assert_ne!(fresh(&red, &home), fresh(&blue, &home));
        assert_eq!(backed(&mut back, &red, &home), fresh(&red, &home));
    }

    fn plain(s: &Settings) -> u32 {
        let (a, p) = super::super::tint::plain(s, Surface::Active);
        let v = |c: f64| c.round() as u32;
        v(a) << 24 | v(p[0]) << 16 | v(p[1]) << 8 | v(p[2])
    }

    fn glass(s: &Settings, w: i32, h: i32) -> Canvas {
        let st = super::super::style(s);
        let mut c = Canvas::new(w as u32, h as u32);
        let all = c.bounds();
        st.draw(&mut c, all, Part::StartPanel, State::Normal, 1);
        c
    }

    fn glasses() -> Vec<Settings> {
        let red = Settings { color: Color::rgb(201, 24, 15), intensity: 75, ..Settings::default() };
        vec![
            Settings::default(),
            red,
            Settings { material: super::super::Material::Smoked, ..red },
            Settings { material: super::super::Material::Molten, ..red },
        ]
    }

    #[test]
    fn the_panels_glass_follows_the_material_and_the_colour() {
        let fill = |s: &Settings| glass(s, 411, 480).get(300, 200);
        let [sky, red, smoked, molten] = glasses().try_into().unwrap();
        let frosted_sky = fill(&sky);
        let frosted_red = fill(&red);
        assert_ne!(frosted_sky, frosted_red, "another colour, another glass");
        let (r, b) = ((frosted_red >> 16) & 0xFF, frosted_red & 0xFF);
        assert!(r > b + 0x40, "the red glass is red: {frosted_red:08x}");
        assert_ne!(fill(&smoked), frosted_red, "Smoked changes it");
        assert_ne!(fill(&molten), frosted_red, "Molten changes it");
        let sky_smoked = Settings { material: super::super::Material::Smoked, ..sky };
        assert!(fill(&sky_smoked) >> 24 > frosted_sky >> 24, "Smoked lets less through");
        assert!(fill(&molten) >> 24 < frosted_red >> 24, "Molten lets more through");
        assert_ne!(fill(&sky_smoked), frosted_sky);
    }

    use crate::pins::fnv;

    #[test]
    fn the_panels_glass_keeps_its_pixels_on_the_shared_painter() {
        let opaque = Settings { transparency: false, ..Settings::default() };
        let names = ["default", "red", "red smoked", "red molten", "opaque"];
        let mut got: Vec<_> = glasses()
            .iter()
            .chain([&opaque])
            .zip(names)
            .map(|(s, name)| (name.to_string(), fnv(&panel(s, 1).atlas)))
            .collect();
        assert_eq!(got.len(), names.len());
        for (s, name) in glasses().iter().zip(names) {
            for (w, h) in [(411, 480), (491, 476)] {
                got.push((format!("{name} {w}x{h}"), fnv(&glass(s, w, h))));
            }
        }
        crate::pins::check("glass/start_panel_glass", &got);
    }

    #[test]
    fn the_panels_colour_moves_as_plain_glass_and_its_alpha_by_1_minus_density() {
        let fill = |s: &Settings| glass(s, 411, 480).get(300, 200);
        let sky = Settings::default();
        let channels = |px: u32| [24, 16, 8, 0].map(|sh| f64::from((px >> sh) & 0xFF));
        let (from, p0) = (channels(fill(&sky)), channels(plain(&sky)));
        for color in [sky.color, Color::rgb(201, 24, 15), Color::rgb(252, 197, 245)] {
            for material in super::super::Material::ALL {
                for intensity in (0..=100).step_by(10) {
                    let s = Settings { color, material, intensity, ..sky };
                    let (to, p1) = (channels(fill(&s)), channels(plain(&s)));
                    let what = format!("{color:?} {material:?} at {intensity}");
                    let (moved, plain_moved) = (to[0] - from[0], p1[0] - p0[0]);
                    assert!(
                        (moved - (1.0 - DENSITY) * plain_moved).abs() <= 1.5,
                        "{what}: alpha moves {moved}, (1 - DENSITY) of plain glass's {plain_moved}"
                    );
                    assert!(to[0] < 255.0, "{what}: the panel stays translucent");
                    for i in 1..4 {
                        let (moved, plain_moved) = (to[i] - from[i], p1[i] - p0[i]);
                        assert!(
                            (moved - plain_moved).abs() <= 1.0,
                            "{what}: channel {i} moves {moved}, exactly as plain glass's {plain_moved}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_right_columns_ink_keeps_3_to_1_on_the_glass_and_a_lit_place_in_every_setting() {
        let l = layout(&sample(Mode::Home, None));
        let rows: Vec<(i32, i32)> = (0..10)
            .filter_map(|i| l.rect(Spot::Place(i)))
            .flat_map(|r| {
                let base = r.y + at::PLACE_BASE;
                (base - 9..base).map(move |y| (r.x + at::PLACE_PEN, y))
            })
            .map(|(x, y)| (x - l.panel.x, y - l.panel.y))
            .collect();
        assert_eq!(rows.len(), 90, "the ten places' letters");
        let (top, bottom) = (2 + SHEEN_ROWS, l.panel.height - 2);
        assert!(rows.iter().all(|&(_, y)| (top..bottom).contains(&y)));
        let hot = super::super::startparts::hot_right();
        let mut dark = 0;
        let (mut worst_rest, mut worst_lit) = (f64::MAX, f64::MAX);
        let mut neither = Vec::new();
        let white = Color::rgb(255, 255, 255);
        for w in super::super::SWATCHES {
            for intensity in (0..=100).step_by(5) {
                for material in super::super::Material::ALL {
                    for transparency in [false, true] {
                        let s = Settings {
                            color: w.color,
                            intensity,
                            material,
                            transparency,
                            ..Settings::default()
                        };
                        let ink = right_ink(&s);
                        dark += usize::from(ink != white);
                        let what = format!(
                            "{} at {intensity} {material:?}, translucent {transparency}",
                            w.name
                        );
                        let px = panel(&s, 1).atlas.get(PANEL_EDGE, top);
                        assert_eq!(px >> 24 == 0xFF, !transparency, "{what}: opaque or not");
                        let lit: Vec<Color> = (at::PLACE_BASE - 9..at::PLACE_BASE)
                            .flat_map(|y| {
                                (at::PLACE_PEN..hot.width as i32 - at::PLACE_PEN)
                                    .map(move |x| crate::raster::over_round(hot.get(x, y), px))
                            })
                            .map(super::shown)
                            .collect();
                        let least = |ink: Color| {
                            let rest = super::shown(px).contrast(ink);
                            let lit = lit.iter().map(|&c| c.contrast(ink)).fold(f64::MAX, f64::min);
                            (rest, lit)
                        };
                        let (rest, lit_k) = least(ink);
                        assert!(rest >= INK_CONTRAST, "{what}: {rest:.2} on the glass, {px:08x}");
                        if lit_k >= INK_CONTRAST {
                            worst_rest = worst_rest.min(rest);
                            worst_lit = worst_lit.min(lit_k);
                            continue;
                        }
                        let other = if ink == white { super::ink(INK_STRONG) } else { white };
                        let (o_rest, o_lit) = least(other);
                        assert!(
                            o_rest.min(o_lit) < INK_CONTRAST && lit_k >= o_lit.min(o_rest),
                            "{what}: {lit_k:.2} lit, the other ink {o_rest:.2} at rest, {o_lit:.2} lit"
                        );
                        neither.push(what);
                    }
                }
            }
        }
        assert!(dark > 0, "a light glass takes the dark ink");
        assert!(worst_rest >= INK_CONTRAST && worst_lit >= INK_CONTRAST);
        assert_eq!(
            neither,
            ["frost at 65 Frosted, translucent true"],
            "the only glass where no ink keeps 3:1 on a lit place"
        );
        let sky = Settings { transparency: false, ..Settings::default() };
        assert_eq!(right_ink(&sky), Color::rgb(255, 255, 255), "Sky keeps white");
    }

    #[test]
    fn a_light_glass_draws_its_places_in_the_dark_ink() {
        let s =
            Settings { color: Color::rgb(252, 251, 252), intensity: 100, ..Settings::default() };
        assert_eq!(right_ink(&s), ink(INK_STRONG), "Frost at 100");
        let style = super::super::style(&s);
        assert_eq!(
            style.text_color(Part::StartPanel, State::Normal),
            Some(ink(INK_STRONG)),
            "the style carries it"
        );
        if !face() {
            return;
        }
        let text = TextRenderer::load(&font());
        let p = sample(Mode::Home, None);
        let l = layout(&p);
        let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
        draw(&mut Default::default(), &mut c, &style, &text, &p, &l, None, true);
        let d = Drawn { c, l };
        let row = d.l.rect(Spot::Place(1)).unwrap();
        assert!(inks(&d, row, INK_STRONG), "Documents in black");
        assert!(!inks(&d, row, INK_RIGHT), "not in white");
    }

    fn inks(d: &Drawn, r: Rect, rgb: u32) -> bool {
        (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| d.at(x, y) == 0xFF00_0000 | rgb))
    }

    /// Within 3 of `rgb` on every channel: a thin stem's coverage can stop short of full, and the
    /// blend rounds down.
    fn inks_near(d: &Drawn, r: Rect, rgb: u32) -> bool {
        let near = |px: u32| {
            [16, 8, 0].iter().all(|&sh| ((px >> sh) as u8).abs_diff((rgb >> sh) as u8) <= 3)
        };
        (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| near(d.at(x, y))))
    }

    fn face() -> bool {
        let text = TextRenderer::load(&font());
        let found = ["Segoe UI", "Noto Sans", "DejaVu Sans"].iter().any(|f| text.has_face(f));
        if !found {
            crate::pins::skipped("none of Segoe UI, Noto Sans or DejaVu Sans is installed");
        }
        found
    }

    fn part_at(part: Part, x: i32, y: i32) -> u32 {
        let st = super::super::style(&Settings::default());
        let img = st.part(part).unwrap();
        let f = img.frame(State::Normal);
        img.atlas.get(f.x + x, f.y + y)
    }

    const LETS_THROUGH: u32 = 153;

    #[test]
    fn the_pieces_on_the_glass_let_it_through() {
        let mut p = sample(Mode::Home, None);
        for place in &mut p.places {
            place.label.clear();
        }
        type Case = (Spot, Option<Spot>, Option<Spot>, Part, State, &'static [(i32, i32)]);
        let place = Spot::Place(1);
        let (shut, arrow) = (Some(Spot::Shutdown), Some(Spot::ShutdownArrow));
        let cases: [Case; 5] = [
            (
                place,
                None,
                Some(place),
                Part::StartHotRight,
                State::Normal,
                &[(69, 5), (5, 24), (130, 10)],
            ),
            (place, None, shut, Part::StartShutdown, State::Normal, &[(4, 4), (4, 14), (67, 8)]),
            (Spot::Shutdown, None, shut, Part::StartShutdown, State::Hot, &[(4, 14), (67, 14)]),
            (
                Spot::Shutdown,
                shut,
                arrow,
                Part::StartShutdownArrow,
                State::Pressed,
                &[(3, 6), (18, 15)],
            ),
            (place, None, None, Part::StartRuleRight, State::Normal, &[(10, 0), (10, 1)]),
        ];
        let segoe = TextRenderer::load(&font()).has_face("Segoe UI");
        let cases = cases.iter().filter(|c| segoe || c.2 != shut);
        let ruby = super::super::SWATCHES.iter().find(|w| w.name == "ruby").unwrap();
        for (color, intensity) in [
            (Settings::default().color, Settings::default().intensity),
            (ruby.color, ruby.intensity),
        ] {
            for material in super::super::Material::ALL {
                let s = Settings { color, intensity, material, ..Settings::default() };
                let style = super::super::style(&s);
                let what = format!("{color:?} {material:?} at {intensity}");
                for &(hot, pressed, spot, part, state, points) in cases.clone() {
                    p.pointer(Some(hot));
                    let d = render_in(&s, &p, pressed);
                    let o = d.l.canvas;
                    let at = |r: Rect| Rect::new(r.x - o.x, r.y - o.y, r.width, r.height);
                    let r = match spot {
                        Some(spot) => d.l.rect(spot).unwrap(),
                        None => *d.l.rules.iter().find(|r| r.x >= d.l.pane.right()).unwrap(),
                    };
                    let mut alone = Canvas::new(o.width as u32, o.height as u32);
                    style.draw(&mut alone, at(r), part, state, 1);
                    let mut want = Canvas::new(o.width as u32, o.height as u32);
                    style.draw(&mut want, at(d.l.panel), Part::StartPanel, State::Normal, 1);
                    style.draw(&mut want, at(r), part, state, 1);
                    for &(x, y) in points {
                        let (cx, cy) = (r.x - o.x + x, r.y - o.y + y);
                        let covers = alone.get(cx, cy) >> 24;
                        assert!(
                            covers > 0 && covers <= LETS_THROUGH,
                            "{what}, {part:?} {state:?} ({x}, {y}): covers {covers} of the glass"
                        );
                        assert_eq!(
                            d.c.get(cx, cy),
                            want.get(cx, cy),
                            "{what}, {part:?} {state:?} ({x}, {y}): the part over the glass"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_panel_is_pinned_with_pictures_arrows_and_folders_grown_and_narrowed() {
        use crate::theme::TextUnits;
        let red = |w: u32, dot: Rect| {
            let mut c = Canvas::new(w, w);
            c.fill_rect(dot, Color::rgb(250, 12, 0));
            Some(c)
        };
        let place = Some(Spot::Place(1));
        let of = |mode, hot, change: &dyn Fn(&mut StartPanel)| {
            let mut p = sample(mode, hot);
            change(&mut p);
            fnv(&render(&p, None).c)
        };
        let arrow = |text, room: i32| {
            of(Mode::Home, None, &|p| {
                p.places[4].submenu = true;
                p.text = text;
                p.fit(text, (room, 1000));
            })
        };
        let tree = |text| {
            of(Mode::Home, None, &|p| {
                p.tree = vec![
                    TreeRow::Folder {
                        name: "Accessories".into(),
                        open: true,
                        icon: red(16, Rect::new(0, 0, 16, 16)),
                    },
                    TreeRow::App { name: "Calculator".into(), icon: None, depth: 1 },
                    TreeRow::App { name: "Notepad".into(), icon: None, depth: 1 },
                ];
                p.text = text;
                p.set_mode(Mode::Programs);
                p.pointer(Some(Spot::Tree(2)));
            })
        };
        let (one, half, two) = (TextUnits::ONE, TextUnits::new(16, 11), TextUnits::new(22, 11));
        let rows = [
            ("lit place", of(Mode::Home, place, &|_| {})),
            (
                "lit place with a picture",
                of(Mode::Home, place, &|p| p.places[1].picture = red(48, Rect::new(0, 0, 48, 48))),
            ),
            (
                "see-through user picture",
                of(Mode::Home, None, &|p| p.user_picture = red(48, Rect::new(20, 20, 8, 8))),
            ),
            ("arrow", arrow(one, 2000)),
            ("arrow at 150%", arrow(half, 2000)),
            ("arrow at 200%", arrow(two, 2000)),
            ("arrow in 400 px", arrow(one, 400)),
            ("arrow in 320 px", arrow(one, 320)),
            (
                "jump list in 320 px",
                of(Mode::Jump(3), Some(Spot::Jump(1)), &|p| p.fit(one, (320, 1000))),
            ),
            ("lit program at 200%", of(Mode::Home, Some(Spot::Program(1)), &|p| p.text = two)),
            ("tree", tree(one)),
            ("tree at 200%", tree(two)),
        ];
        crate::pins::check("glass/start_panel_states", &rows.map(|(k, h)| (k.to_string(), h)));
    }

    #[test]
    fn the_picture_stays_on_the_last_place_lit() {
        let mut p = sample(Mode::Home, Some(Spot::Place(1)));
        let mut red = Canvas::new(48, 48);
        red.fill_rect(red.bounds(), Color::rgb(250, 12, 0));
        p.places[1].picture = Some(red);
        p.pointer(None);
        let d = render(&p, None);
        assert_eq!(d.at(336, 4), 0xFFFA_0C00, "Documents' picture, nothing lit");
        p.pointer(Some(Spot::Program(0)));
        let d = render(&p, None);
        assert_eq!(
            d.at(308, -6),
            part_at(Part::StartPictureFrame, 4, 20),
            "a program row brings the framed picture back"
        );
    }

    fn typed(typed: &str, then: Option<EditKey>) -> StartPanel {
        let mut p = StartPanel::new();
        p.key(crate::keys::Key::Edit(EditKey::Insert(typed.into())));
        if let Some(k) = then {
            p.key(crate::keys::Key::Edit(k));
        }
        p
    }

    /// The column that inverts between the blink's two halves.
    fn caret_x(p: &StartPanel) -> Option<i32> {
        let style = super::super::style(&Settings::default());
        let text = TextRenderer::load(&font());
        let l = layout(p);
        let drawn = |on| {
            let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
            draw(&mut Default::default(), &mut c, &style, &text, p, &l, None, on);
            c
        };
        let (on, off) = (drawn(true), drawn(false));
        let field = l.rect(Spot::Search).unwrap();
        let (_, cy, ch) = at::CARET;
        (field.x..field.right()).find(|&x| {
            (0..ch).all(|dy| {
                let (x, y) = (x - l.canvas.x, field.y + cy + dy - l.canvas.y);
                on.get(x, y) == 0xFF00_0000 | (!off.get(x, y) & 0x00FF_FFFF)
            })
        })
    }

    #[test]
    fn a_selected_run_in_the_search_field_is_on_the_selection_blue() {
        let field = |p: &StartPanel| {
            let d = render(p, None);
            let f = d.l.rect(Spot::Search).unwrap();
            let (_, cy, ch) = at::CARET;
            inks(&d, Rect::new(f.x, f.y + cy, at::TEXT_RIGHT, ch), 0x1A6EE0)
        };
        let shift_home = EditKey::Home { select: true };
        assert!(field(&typed("notepad", Some(shift_home.clone()))), "selected");
        assert!(!field(&typed("notepad", None)), "nothing selected");
        let mut away = typed("notepad", Some(shift_home));
        away.key(crate::keys::Key::Tab { back: false });
        assert_ne!(away.focus(), Spot::Search);
        assert!(!field(&away), "the keyboard left the field");
    }

    #[test]
    fn a_long_query_scrolls_to_keep_the_caret_in_the_field() {
        let long = "a long search for something past the field's right edge";
        let p = typed(long, None);
        let field = layout(&p).rect(Spot::Search).unwrap();
        let x = caret_x(&p).expect("the caret shows");
        assert!(
            x > field.x + at::TEXT_RIGHT / 2 && x < field.x + 1 + at::TEXT_RIGHT,
            "the caret at the end stands near the field's right, inside it: {x}"
        );
        let home = EditKey::Home { select: false };
        // The a inks its pen's column.
        assert_eq!(caret_x(&typed(long, Some(home))), Some(field.x + at::CARET.0 - 1));
    }

    #[test]
    fn the_caret_shows_in_the_blinks_visible_half_only() {
        let p = sample(Mode::Home, None);
        let l = layout(&p);
        let field = l.rect(Spot::Search).unwrap();
        let (cx, cy, ch) = at::CARET;
        let style = super::super::style(&Settings::default());
        let text = TextRenderer::load(&font());
        let caret_at = |on: bool| {
            let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
            draw(&mut Default::default(), &mut c, &style, &text, &p, &l, None, on);
            (0..ch)
                .map(|dy| c.get(field.x + cx, field.y + cy + dy - l.canvas.y))
                .collect::<Vec<u32>>()
        };
        let black = 0xFF00_0000 | INK_STRONG;
        assert!(caret_at(true).iter().all(|&px| px == black), "on");
        assert!(caret_at(false).iter().all(|&px| px != black), "off");
    }

    #[test]
    fn a_dark_line_icon_reads_in_every_row_of_a_dark_panel_and_stays_dark_on_a_light_one() {
        use crate::icon::testing::{GLYPH_GREY, dark_glyph};
        let onyx = Settings {
            style: super::super::Style::Onyx,
            ..crate::glass::in_mode(crate::glass::Mode::Dark)
        };
        for (settings, dark) in [
            (crate::glass::in_mode(crate::glass::Mode::Dark), true),
            (onyx, true),
            (Settings::default(), false),
        ] {
            let mut programs = sample(Mode::Home, None);
            programs.tree =
                vec![TreeRow::App { name: "User Accounts".into(), icon: None, depth: 0 }];
            programs.set_mode(Mode::Programs);
            let panels = [
                (sample(Mode::Home, None), Spot::Program(0)),
                (programs, Spot::Tree(0)),
                (sample(Mode::Search, None), Spot::Result(0, 0)),
                (sample(Mode::Jump(1), None), Spot::Jump(0)),
            ];
            for (mut p, spot) in panels {
                let grey = Some(dark_glyph(16, 1));
                match spot {
                    Spot::Program(i) => p.pinned[i].icon = grey,
                    Spot::Tree(i) => match &mut p.tree[i] {
                        TreeRow::App { icon, .. } | TreeRow::Folder { icon, .. } => *icon = grey,
                    },
                    Spot::Result(g, k) => p.results[g].rows[k].icon = grey,
                    _ => p.jump[0].rows[0].icon = grey,
                }
                let d = render_in(&settings, &p, None);
                let row = d.l.rect(spot).unwrap();
                let kept = inks(&d, row, GLYPH_GREY.argb() & 0xFF_FFFF);
                assert_eq!(kept, !dark, "{spot:?}: the icon's own grey");
            }
        }
    }

    /// The button, then the arrow.
    fn shut_down_halves(
        s: &Settings,
        p: &StartPanel,
        pressed: Option<Spot>,
        d: i32,
    ) -> [Canvas; 2] {
        let style = super::super::style(s).at_scale(d);
        let text = TextRenderer::load(&font());
        let l = layout(p).scaled(d);
        let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
        draw(&mut Default::default(), &mut c, &style, &text, p, &l, pressed, true);
        [Spot::Shutdown, Spot::ShutdownArrow].map(|s| {
            let r = l.rect(s).unwrap();
            c.copy_rect(Rect::new(r.x - l.canvas.x, r.y - l.canvas.y, r.width, r.height))
        })
    }

    fn keyed(mode: Mode, to: Spot) -> StartPanel {
        let mut p = sample(mode, None);
        assert_eq!(p.focus_on(to), crate::startpanel::Event::Redraw, "{to:?} takes the keys");
        p
    }

    #[test]
    fn a_key_lights_the_shut_down_half_it_stands_on_and_the_pointer_both() {
        lights_shut_down(&Settings::default(), "glass/start_shut_down");
        lights_shut_down(
            &crate::glass::in_mode(crate::glass::Mode::Dark),
            "glass/start_shut_down_dark",
        );
    }

    fn lights_shut_down(s: &Settings, pin: &str) {
        let states = [
            ("rest", sample(Mode::Home, None), None),
            ("pointer", sample(Mode::Home, Some(Spot::ShutdownArrow)), None),
            ("held", sample(Mode::Home, Some(Spot::Shutdown)), Some(Spot::Shutdown)),
            ("key button", keyed(Mode::Home, Spot::Shutdown), None),
            ("key arrow", keyed(Mode::Home, Spot::ShutdownArrow), None),
            ("search", sample(Mode::Search, None), None),
            ("search pointer", sample(Mode::Search, Some(Spot::Shutdown)), None),
            ("search key button", keyed(Mode::Search, Spot::Shutdown), None),
            ("search key arrow", keyed(Mode::Search, Spot::ShutdownArrow), None),
        ];
        let mut got = Vec::new();
        for d in [1, 2] {
            let drawn: Vec<[Canvas; 2]> =
                states.iter().map(|(_, p, pressed)| shut_down_halves(s, p, *pressed, d)).collect();
            let lit =
                |k: usize, rest: usize| [0, 1].map(|half| drawn[k][half] != drawn[rest][half]);
            assert_eq!(lit(1, 0), [true, true], "the pointer lights both halves at {d}");
            assert_eq!(lit(2, 0), [true, true], "a press holds both halves at {d}");
            assert_eq!(lit(2, 1), [true, true], "held is not hot at {d}");
            assert_eq!(lit(3, 0), [true, false], "a key on the button lights it alone at {d}");
            assert_eq!(lit(4, 0), [false, true], "a key on the arrow lights it alone at {d}");
            assert_eq!(
                lit(6, 5),
                [false, false],
                "the light button stays at rest under the pointer at {d}"
            );
            assert_eq!(
                lit(7, 5),
                [true, false],
                "a key on the light button lights it alone at {d}"
            );
            assert_eq!(lit(8, 5), [false, true], "a key on the light arrow lights it alone at {d}");
            for ((name, ..), [button, arrow]) in states.iter().zip(&drawn) {
                got.push((format!("{name} button {d}"), fnv(button)));
                got.push((format!("{name} arrow {d}"), fnv(arrow)));
            }
        }
        crate::pins::check(pin, &got);
    }

    #[test]
    fn the_power_button_reads_its_action() {
        let mut got = Vec::new();
        let mut drawn = Vec::new();
        for d in [1, 2] {
            for b in crate::startpanel::PowerButton::ALL {
                let mut p = sample(Mode::Home, None);
                p.power = b;
                let [button, arrow] = shut_down_halves(&Settings::default(), &p, None, d);
                got.push((format!("{} {d}", b.name()), fnv(&button)));
                drawn.push((button, arrow));
            }
        }
        let (rest, rest_arrow) = &drawn[0];
        for (button, arrow) in &drawn[1..4] {
            assert_ne!(button, rest, "each action has its own label");
            assert_eq!(arrow, rest_arrow, "the arrow stays");
        }
        crate::pins::check("glass/start_power_button", &got);
    }

    #[test]
    fn dark_panels_pin_at_scale_1_and_2() {
        crate::pins::fonts();
        let mut programs = sample(Mode::Home, None);
        programs.tree = ["Calculator", "Notepad", "Paint"]
            .map(|name| TreeRow::App { name: name.into(), icon: None, depth: 0 })
            .into();
        programs.set_mode(Mode::Programs);
        programs.pointer(Some(Spot::Tree(1)));
        let states = [
            ("home", sample(Mode::Home, Some(Spot::Program(2))), Spot::Program(2)),
            ("programs", programs, Spot::Tree(1)),
            ("search", sample(Mode::Search, None), Spot::Result(0, 0)),
            ("jump", sample(Mode::Jump(1), Some(Spot::Jump(1))), Spot::Jump(1)),
            ("search key shut down", keyed(Mode::Search, Spot::Shutdown), Spot::Shutdown),
        ];
        let text = TextRenderer::load(&font());
        let ink = super::super::DARK_TEXT.argb() & 0xFF_FFFF;
        let mut got = Vec::new();
        for d in [1, 2] {
            let style =
                super::super::style(&crate::glass::in_mode(crate::glass::Mode::Dark)).at_scale(d);
            for (name, p, lit) in &states {
                let l = layout(p).scaled(d);
                let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
                draw(&mut Default::default(), &mut c, &style, &text, p, &l, None, true);
                let drawn = Drawn { c, l };
                let pane = drawn.l.pane;
                assert!(!inks(&drawn, pane, 0xFF_FFFF), "{name} at {d}: no white on the pane");
                let row = drawn.l.rect(*lit).unwrap();
                assert!(
                    inks_near(&drawn, row, ink),
                    "{name} at {d}: the lit row's name in dark Glass's text"
                );
                got.push((format!("{name} {d}"), fnv(&drawn.c)));
            }
        }
        crate::pins::check("glass/start_panel_dark", &got);
    }

    #[test]
    fn a_jump_lists_tasks_draw_under_their_own_title() {
        crate::pins::fonts();
        let mut p = sample(Mode::Jump(3), None);
        p.jump = vec![
            section("Recent", &["notes.txt", "todo.txt"]),
            section("Tasks", &["New Window", "Compose Message"]),
        ];
        let text = TextRenderer::load(&font());
        let mut got = Vec::new();
        for (name, lit) in [("tasks", None), ("task lit", Some(Spot::Jump(3)))] {
            let mut p = p.clone();
            p.pointer(lit);
            for d in [1, 2] {
                let style = super::super::style(&Settings::default()).at_scale(d);
                let l = layout(&p).scaled(d);
                let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
                draw(&mut Default::default(), &mut c, &style, &text, &p, &l, None, true);
                let drawn = Drawn { c, l };
                let (tasks, head) = drawn.l.headers[1];
                assert_eq!(tasks, 1);
                let (rx, ry) = (head.right() - 2 * d, head.y + at::JUMP_RULE_Y * d);
                assert_ne!(
                    drawn.at(rx, ry),
                    drawn.at(rx, ry - 3 * d),
                    "{name} at {d}: Tasks has a rule"
                );
                let title = Rect::new(head.x, head.y + 4 * d, 30 * d, 9 * d);
                if face() {
                    assert!(inks_near(&drawn, title, INK_HEADER), "{name} at {d}: Tasks");
                }
                if lit.is_some() && d == 1 {
                    let r = drawn.l.rect(Spot::Jump(3)).unwrap();
                    assert_eq!(
                        drawn.at(r.x + 2, r.y + 6),
                        part_at(Part::StartHotJump, 2, 5),
                        "the lit task is boxed"
                    );
                }
                got.push((format!("{name} {d}"), fnv(&drawn.c)));
            }
        }
        assert_ne!(got[0].1, got[2].1, "the lit task differs from the rest");
        crate::pins::check("glass/start_panel_tasks", &got);
    }

    #[test]
    fn closed_up_places_keep_their_text_and_arrow_inside_their_rows() {
        let mut p = sample(Mode::Home, None);
        p.places[4].submenu = true;
        p.room = Some((1024, 300));
        let plain = render(&p, None);
        p.pointer(Some(Spot::Place(5)));
        let d = render(&p, None);
        let row = d.l.rect(Spot::Place(5)).expect("Computer shows");
        assert_eq!(row.height, 20, "closed up");
        let mid = (row.x + 2, row.y + row.height / 2);
        assert_ne!(d.at(mid.0, mid.1), plain.at(mid.0, mid.1), "the row lights");
        if face() {
            for k in [4, 5] {
                let r = d.l.rect(Spot::Place(k)).unwrap();
                let inside = Rect::new(r.x, r.y, r.width, r.height);
                let gap = Rect::new(r.x, r.bottom(), r.width, 2);
                assert!(inks_near(&d, inside, INK_RIGHT), "place {k} inks its row");
                assert!(!inks_near(&d, gap, INK_RIGHT), "place {k} keeps out of the gap");
            }
            let r = d.l.rect(Spot::Place(4)).unwrap();
            let arrow = Rect::new(r.x + at::PLACE_ARROW.0, r.y, 8, r.height);
            assert!(inks_near(&d, arrow, INK_RIGHT), "the arrow stands in its row");
        }
    }

    #[test]
    fn a_backed_draw_follows_the_text_size() {
        let text = TextRenderer::load(&font());
        let style = super::super::style(&Settings::default());
        let draw_at = |back: Option<&mut Backing>, p: &StartPanel| {
            let l = layout(p);
            let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
            let mut fresh = Backing::default();
            draw(back.unwrap_or(&mut fresh), &mut c, &style, &text, p, &l, None, true);
            c.pixels
        };
        let home = sample(Mode::Home, None);
        let mut grown = sample(Mode::Home, None);
        grown.text = crate::theme::TextUnits::new(22, 11);
        let mut back = Backing::default();
        draw_at(Some(&mut back), &home);
        assert_eq!(draw_at(Some(&mut back), &grown), draw_at(None, &grown));
    }

    #[test]
    fn without_glass_the_panel_is_opaque() {
        let p = sample(Mode::Home, Some(Spot::Place(2)));
        let l = layout(&p);
        let text = interfaces::start_panel_text();
        let opaque_glass = Settings { transparency: false, ..Settings::default() };
        let looks = [
            (interfaces::theme_for(Interface::Classic), Settings::default()),
            (interfaces::theme_for(Interface::Blue), Settings::default()),
            (interfaces::glass(&opaque_glass), opaque_glass),
        ];
        let corner = [5, 3, 2, 1, 1];
        for (theme, glass) in looks {
            let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
            interfaces::draw_start_panel(
                &mut Default::default(),
                &mut c,
                &theme,
                &glass,
                &text,
                &p,
                &l,
                None,
                true,
            );
            for y in 0..l.panel.height {
                let cut = corner.get(y as usize).copied().unwrap_or(0);
                for x in cut..l.panel.width - cut {
                    let px = c.get(x, y - l.canvas.y);
                    assert_eq!(px >> 24, 0xFF, "{:?} ({x}, {y}): {px:08x}", theme.look);
                }
            }
        }
        let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
        let glass = interfaces::theme_for(Interface::Glass);
        let d = Settings::default();
        interfaces::draw_start_panel(
            &mut Default::default(),
            &mut c,
            &glass,
            &d,
            &text,
            &p,
            &l,
            None,
            true,
        );
        assert!(c.get(300, 420 - l.canvas.y) >> 24 < 0xFF, "Glass is translucent");
    }

    #[test]
    fn a_settings_result_draws_its_keyword_after_the_page_in_every_look() {
        crate::pins::fonts();
        let text = TextRenderer::load(&font());
        let with = |name: &str, detail: &str| {
            let mut p = sample(Mode::Search, None);
            p.set_results(vec![ResultGroup {
                title: "Settings (1)".into(),
                rows: vec![ResultRow { name: name.into(), icon: None, detail: detail.into() }],
            }]);
            p
        };
        let blank = with("", "");
        let bare = with("Advanced", "");
        let keyed = with("Advanced", "low disk space");
        let differ = |a: &Drawn, b: &Drawn| -> Vec<(i32, i32)> {
            (0..b.c.height as i32)
                .flat_map(|y| (0..b.c.width as i32).map(move |x| (x, y)))
                .filter(|&(x, y)| a.c.get(x, y) != b.c.get(x, y))
                .map(|(x, y)| (x + b.l.canvas.x, y + b.l.canvas.y))
                .collect()
        };
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for d in [1, 2] {
                let theme = interfaces::theme_for(look).scaled(d);
                let glass = Settings::default();
                let draw = |p: &StartPanel| {
                    let l = layout(p).scaled(d);
                    let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
                    interfaces::draw_start_panel(
                        &mut Default::default(),
                        &mut c,
                        &theme,
                        &glass,
                        &text,
                        p,
                        &l,
                        None,
                        true,
                    );
                    Drawn { c, l }
                };
                let (blank, bare, keyed) = (draw(&blank), draw(&bare), draw(&keyed));
                let row = keyed.l.rect(Spot::Result(0, 0)).expect("the result row");
                let name_end =
                    (differ(&blank, &bare).iter()).map(|&(x, _)| x).max().expect("the name draws");
                let keyword = differ(&bare, &keyed);
                assert!(!keyword.is_empty(), "{look:?} at {d}: the keyword draws");
                assert!(
                    (keyword.iter()).all(|&(x, y)| row.contains(x, y) && x > name_end),
                    "{look:?} at {d}: the keyword stays in the row, right of the name"
                );
                got.push((format!("{look:?} {d}"), fnv(&keyed.c)));
            }
        }
        crate::pins::check("glass/start_panel_setting_keyword", &got);
    }

    fn onyx() -> Settings {
        Settings { style: crate::glass::Style::Onyx, ..Settings::default() }
    }

    /// No jump lists, and a grey line under each pinned name.
    fn onyx_sample(mode: Mode, hot: Option<Spot>) -> StartPanel {
        let mut p = sample(mode, None);
        p.shape = Shape::Onyx;
        p.jump.clear();
        for (k, r) in p.pinned.iter_mut().enumerate() {
            r.detail = Some(format!("Pinned {k}"));
        }
        for r in &mut p.frequent {
            r.jump = false;
        }
        p.pointer(hot);
        p
    }

    #[test]
    fn onyx_panels_pin_at_scale_1_and_2() {
        crate::pins::fonts();
        let mut programs = onyx_sample(Mode::Home, None);
        programs.tree = ["Calculator", "Notepad", "Paint"]
            .map(|name| TreeRow::App { name: name.into(), icon: None, depth: 0 })
            .into();
        programs.set_mode(Mode::Programs);
        programs.pointer(Some(Spot::Tree(1)));
        let mut keyed = onyx_sample(Mode::Home, None);
        keyed.focus_on(Spot::Lock);
        let mut place_lit = onyx_sample(Mode::Home, None);
        place_lit.places[1].picture = Some({
            let mut c = Canvas::new(48, 48);
            c.fill_rect(Rect::new(8, 8, 32, 32), Color::rgb(230, 200, 90));
            c
        });
        place_lit.pointer(Some(Spot::Place(1)));
        let states = [
            ("home", onyx_sample(Mode::Home, Some(Spot::Program(3))), None),
            ("place", place_lit, None),
            ("programs", programs, None),
            ("search", onyx_sample(Mode::Search, None), None),
            ("power hot", onyx_sample(Mode::Home, Some(Spot::Shutdown)), None),
            ("lock keyed arrow held", keyed, Some(Spot::ShutdownArrow)),
        ];
        let text = TextRenderer::load(&font());
        let mut got = Vec::new();
        for d in [1, 2] {
            let style = super::super::style(&onyx()).at_scale(d);
            for (name, p, pressed) in &states {
                let l = layout(p).scaled(d);
                let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
                draw(&mut Default::default(), &mut c, &style, &text, p, &l, *pressed, true);
                assert_eq!(c.get(0, 0), 0, "{name} at {d}: the top corner is clear");
                got.push((format!("{name} {d}"), fnv(&c)));
            }
        }
        crate::pins::check("glass/onyx_start_panel", &got);
    }

    #[test]
    fn with_transparency_off_the_onyx_right_column_is_opaque() {
        let text = TextRenderer::load(&font());
        for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
            for transparency in [true, false] {
                let s = Settings { mode, transparency, ..onyx() };
                for d in [1, 2] {
                    let style = super::super::style(&s).at_scale(d);
                    let p = onyx_sample(Mode::Home, None);
                    let l = layout(&p).scaled(d);
                    let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
                    draw(&mut Default::default(), &mut c, &style, &text, &p, &l, None, true);
                    let drawn = Drawn { c, l };
                    let (panel, pane) = (drawn.l.panel, drawn.l.pane);
                    let below_corners = panel.y + 8 * d;
                    let clear = (below_corners..panel.bottom())
                        .flat_map(|y| (pane.right()..panel.right()).map(move |x| (x, y)))
                        .filter(|&(x, y)| drawn.at(x, y) >> 24 != 0xFF)
                        .count();
                    let what = format!("{mode:?} at {d}, transparency {transparency}");
                    assert_eq!(clear == 0, !transparency, "{what}: {clear} see-through pixels");
                }
            }
        }
    }

    #[test]
    fn an_onyx_panel_in_high_contrast_paints_its_frame_and_buttons_in_the_scheme() {
        let hc = Settings { contrast: Some(Contrast::Black), ..onyx() };
        let drawn = render_in(&hc, &onyx_sample(Mode::Home, None), None);
        let panel = drawn.l.panel;
        assert_eq!(
            drawn.at(panel.right() - 6, panel.bottom() - 6),
            0xFF00_0000,
            "the frame is the black face"
        );
        let group = [Spot::Shutdown, Spot::ShutdownArrow].map(|k| drawn.l.rect(k).unwrap());
        let group = group[0].union(&group[1]);
        let coloured = (group.y..group.bottom())
            .flat_map(|y| (group.x..group.right()).map(move |x| (x, y)))
            .map(|(x, y)| drawn.at(x, y))
            .filter(|&px| {
                let [r, g, b] = [16, 8, 0].map(|k| (px >> k) & 0xFF);
                px >> 24 > 0 && (r != g || g != b)
            })
            .count();
        assert_eq!(coloured, 0, "the buttons are black and white");
    }

    #[test]
    fn a_lit_right_column_row_in_high_contrast_rings_at_4_5_to_1_against_the_panel() {
        let place = Spot::Place(1);
        for (look, sample) in [
            (Settings::default(), sample(Mode::Home, None)),
            (onyx(), onyx_sample(Mode::Home, None)),
        ] {
            for c in Contrast::ALL {
                let s = Settings { contrast: Some(c), ..look };
                let what = format!("{:?} {}", s.style, c.name());
                let mut p = sample.clone();
                let rest = render_in(&s, &p, None);
                p.pointer(Some(place));
                let lit = render_in(&s, &p, None);
                let r = lit.l.rect(place).unwrap();
                let ringed: Vec<f64> = (r.y..r.bottom())
                    .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
                    .filter(|&(x, y)| lit.at(x, y) != rest.at(x, y))
                    .map(|(x, y)| shown(lit.at(x, y)).contrast(shown(rest.at(x, y))))
                    .filter(|&k| k >= 4.5)
                    .collect();
                assert!(
                    ringed.len() >= 2 * r.width as usize,
                    "{what}: the lit row's ring runs its width at 4.5:1 or more, {} px",
                    ringed.len()
                );
            }
        }
    }

    #[test]
    fn a_lit_left_column_row_in_high_contrast_rings_at_4_5_to_1_against_the_panel() {
        let rows = [
            (Mode::Home, Spot::Program(3)),
            (Mode::Home, Spot::AllPrograms),
            (Mode::Search, Spot::Result(0, 2)),
        ];
        // The Onyx sample has no jump list.
        let jump = (Mode::Jump(1), Spot::Jump(1));
        for (look, sample, jumps) in [
            (Settings::default(), sample as fn(Mode, Option<Spot>) -> StartPanel, true),
            (onyx(), onyx_sample, false),
        ] {
            for c in Contrast::ALL {
                let s = Settings { contrast: Some(c), ..look };
                for (mode, spot) in rows.into_iter().chain(jumps.then_some(jump)) {
                    let what = format!("{:?} {} {spot:?}", s.style, c.name());
                    let mut p = sample(mode, None);
                    let rest = render_in(&s, &p, None);
                    p.pointer(Some(spot));
                    let lit = render_in(&s, &p, None);
                    // A result's box runs a pixel past its row.
                    let r = lit.l.rect(spot).unwrap();
                    let ringed = (r.y..=r.bottom())
                        .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
                        .filter(|&(x, y)| lit.at(x, y) != rest.at(x, y))
                        .map(|(x, y)| shown(lit.at(x, y)).contrast(shown(rest.at(x, y))))
                        .filter(|&k| k >= 4.5)
                        .count();
                    assert!(
                        ringed >= 2 * r.width as usize,
                        "{what}: the lit row's ring runs its width at 4.5:1 or more, {ringed} px"
                    );
                }
            }
        }
    }

    #[test]
    fn in_high_contrast_the_panel_greys_no_line_of_text() {
        crate::pins::fonts();
        let scheme = Contrast::Two;
        // It has no red in what the pane draws above the search field's white caret.
        let grey = |d: &Drawn| {
            let (r, field) = (d.l.pane.inset(4), d.l.rect(Spot::Search).unwrap());
            (r.y..r.bottom().min(field.y))
                .any(|y| (r.x..r.right()).any(|x| (d.at(x, y) >> 16) & 0xFF > 0x20))
        };
        let mut found = sample(Mode::Search, None);
        found.set_results(vec![ResultGroup {
            title: "Files (1)".into(),
            rows: vec![ResultRow { detail: "Documents".into(), ..row("notes.txt") }],
        }]);
        let mut none = sample(Mode::Search, None);
        none.set_results(Vec::new());
        assert!(none.no_match());
        let rows = [
            ("a result's folder", Settings::default(), found),
            ("no results", Settings::default(), none),
            ("a pinned program's detail", onyx(), onyx_sample(Mode::Home, None)),
        ];
        let greyed: Vec<&str> = (rows.iter())
            .filter(|(_, look, p)| {
                let look = Settings { contrast: Some(scheme), ..*look };
                grey(&render_in(&look, p, None))
            })
            .map(|&(what, ..)| what)
            .collect();
        assert!(greyed.is_empty(), "greyed: {greyed:?}");
    }

    #[test]
    fn in_high_contrast_shut_down_shows_the_pointer_and_its_label_while_searching() {
        for c in Contrast::ALL {
            let s = Settings { contrast: Some(c), ..Settings::default() };
            let cs = c.colors();
            let (rest, on) =
                (sample(Mode::Search, None), sample(Mode::Search, Some(Spot::Shutdown)));
            let [rest, hot, held] = [(&rest, None), (&on, None), (&on, Some(Spot::Shutdown))]
                .map(|(p, pressed)| render_in(&s, p, pressed));
            let r = rest.l.rect(Spot::Shutdown).unwrap();
            let count = |of: &dyn Fn(i32, i32) -> bool| {
                (r.y..r.bottom())
                    .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
                    .filter(|&(x, y)| of(x, y))
                    .count()
            };
            let lit = count(&|x, y| hot.at(x, y) != rest.at(x, y));
            assert!(lit >= r.width as usize, "{c:?}: the pointer changes {lit} px");
            let filled = count(&|x, y| held.at(x, y) == cs.hilight.argb());
            assert!(filled > (r.width * r.height / 2) as usize, "{c:?}: held fills {filled} px");
            let label = count(&|x, y| held.at(x, y) == cs.hilight_text.argb());
            assert!(label > 20, "{c:?}: its label has {label} px");
        }
    }

    #[test]
    fn onyx_menu_draws_the_onyx_menu_in_its_mode_whatever_the_glass_mode() {
        use crate::glass::Mode::{Dark, Light};
        let p = onyx_sample(Mode::Home, Some(Spot::Program(3)));
        let l = layout(&p);
        let text = TextRenderer::load(&font());
        let drawn = |mode, onyx_menu| {
            let glass = Settings { mode, onyx_menu, ..onyx() };
            let dark = mode == Dark;
            let theme =
                interfaces::theme_with(Interface::Glass, crate::blue::Variant::Blue, dark, &glass);
            let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
            interfaces::draw_start_panel(
                &mut Default::default(),
                &mut c,
                &theme,
                &glass,
                &text,
                &p,
                &l,
                None,
                true,
            );
            c.pixels
        };
        assert_eq!(drawn(Dark, Some(Light)), drawn(Light, None), "light in dark mode");
        assert_eq!(drawn(Light, Some(Dark)), drawn(Dark, None), "dark in light mode");
        assert_ne!(drawn(Dark, None), drawn(Light, None), "left out, it follows the mode");
    }
}
