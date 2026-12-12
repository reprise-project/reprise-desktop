//! Where the Start panel's parts go in each mode, and which spot a point falls on. Panel coordinates: the glass's top-left is (0, 0); the user picture stands above it, so the canvas starts above 0.
//! The Glass panel stands 411x476 at 100% text, the Onyx one 406x498, and both grow with the text size ([`StartPanel::text`]).
//! Onyx's search field and buttons stand on the frame below its pane, and its pane keeps its width in Search mode, where the places stay.
//! With both pinned and frequent programs the rule between them adds 4 px and everything from All Programs down moves with it; program rows that do not fit above the All Programs rule are not shown. Onyx's rule takes 8 px.
//! On a screen too short for the panel ([`StartPanel::room`]) program rows come off the list, 38 px each, and everything from All Programs down moves up with them; the places close up to fit above Shut down.
//! On a screen too narrow for it, or too short to hold its places at their closest, the text size steps down ([`StartPanel::fit`]); on a narrow one the jump pane narrows too; at 100% the right column narrows by up to 40 px (Onyx's by 8), then the left one by up to 51 px.

use super::{Mode, Shape, Spot, StartPanel};
use crate::raster::Rect;

pub const W: i32 = 411;
pub const H: i32 = 476;
pub const JUMP_W: i32 = 491;
pub const OVERHANG: i32 = 26;
const PICTURE_FRAME: Rect = Rect::new(304, -OVERHANG, 64, 62);

// The white left pane: wider in Search mode and while a jump list shows. Its last 45 rows are the band the field stands on.
const PANE: Rect = Rect::new(9, 9, 250, 458);
const SEARCH_PANE_W: i32 = 393;
const JUMP_PANE_W: i32 = 473;

const ROW_X: i32 = 11;
const ROW_W: i32 = 246;
const PROGRAM_TOP: i32 = 10;
const PROGRAM_H: i32 = 38;
/// Where a program row with a jump list splits, design px in from the row's left: right of it
/// is the arrow that opens the list.
pub const SPLIT_X: i32 = 218;
const PIN_RULE_H: i32 = 4;
const PIN_RULE_DOWN: i32 = 2;
const LEFT_RULE_X: i32 = 20;
const LEFT_RULE_W: i32 = 232;
const RULE_H: i32 = 1;

// From the bottom up: the rule over All Programs, the All Programs row, the search field and its clear button, Shut down and its arrow.
const ALL_RULE_Y: i32 = 391;
const ALL_PROGRAMS: Rect = Rect::new(ROW_X, 395, ROW_W, 23);
const SEARCH: Rect = Rect::new(21, 434, super::search::FIELD.0, super::search::FIELD.1);
const CLEAR: Rect = Rect::new(220, 435, 21, 20);
const SHUTDOWN: Rect = Rect::new(267, 434, 72, 22);
const SHUTDOWN_ARROW: Rect = Rect::new(339, 434, 22, 22);

const TREE_TOP: i32 = 10;
pub const TREE_ROW_H: i32 = 19;
pub const TREE_INDENT: i32 = 19;
const TREE_BAR_X: i32 = 242;
const TREE_BAR_W: i32 = 16;

// Search results: group headers, then rows, down to the bottom of the All Programs row.
const RESULTS_TOP: i32 = 26;
const HEADER_X: i32 = 17;
const HEADER_W: i32 = 375;
pub const HEADER_H: i32 = 21;
const RESULT_X: i32 = 25;
const RESULT_W: i32 = 371;
pub const RESULT_H: i32 = 21;
pub const GROUP_GAP: i32 = 11;

const JUMP_PANE: Rect = Rect::new(259, 9, 223, 413);
const JUMP_X: i32 = 274;
const JUMP_ROW_W: i32 = 204;
const JUMP_HEADER_Y: i32 = 12;
const JUMP_ROW_H: i32 = 22;
/// Between one jump section's last row and the next section's title.
const JUMP_SECTION_GAP: i32 = 6;

const PLACE_X: i32 = 266;
const PLACE_W: i32 = 138;
const PLACE_TOP: i32 = 44;
const PLACE_H: i32 = 33;
const PLACE_PITCH: i32 = 35;
const PLACE_PITCH_LEAST: i32 = 22;
const PLACE_RULE_H: i32 = 3;
const PLACE_RULE_X: i32 = 274;
const PLACE_RULE_W: i32 = 124;
const PLACE_RULE_LINE: i32 = 2;

/// The most the right column narrows at 100% text: the panel's right edge stays 10 px past the Shut down arrow.
const NARROW_MOST: i32 = 40;
/// The most the left column narrows past that: the panel stands 320 px wide.
const SHIFT_MOST: i32 = 51;

/// A panel's sizes at 100% text, design px: the Glass one's from the constants above, and Onyx's.
struct Geo {
    w: i32,
    h: i32,
    overhang: i32,
    picture_frame: Rect,
    pane: Rect,
    pin_rule_h: i32,
    pin_rule_down: i32,
    all_rule_y: i32,
    all_programs: Rect,
    search: Rect,
    clear: Rect,
    shutdown: Rect,
    /// Onyx's lock button, between the power button and the arrow.
    lock: Option<Rect>,
    shutdown_arrow: Rect,
    /// The pane's width in Search mode; a pane that keeps its width keeps the places beside it.
    search_pane_w: i32,
    header_w: i32,
    result_w: i32,
    place_x: i32,
    place_w: i32,
    place_rule_x: i32,
    place_rule_w: i32,
    narrow_most: i32,
}

const GLASS: Geo = Geo {
    w: W,
    h: H,
    overhang: OVERHANG,
    picture_frame: PICTURE_FRAME,
    pane: PANE,
    pin_rule_h: PIN_RULE_H,
    pin_rule_down: PIN_RULE_DOWN,
    all_rule_y: ALL_RULE_Y,
    all_programs: ALL_PROGRAMS,
    search: SEARCH,
    clear: CLEAR,
    shutdown: SHUTDOWN,
    lock: None,
    shutdown_arrow: SHUTDOWN_ARROW,
    search_pane_w: SEARCH_PANE_W,
    header_w: HEADER_W,
    result_w: RESULT_W,
    place_x: PLACE_X,
    place_w: PLACE_W,
    place_rule_x: PLACE_RULE_X,
    place_rule_w: PLACE_RULE_W,
    narrow_most: NARROW_MOST,
};

const ONYX_OVERHANG: i32 = 24;
// Onyx's bottom band: the field under the pane, then the power, lock and arrow buttons, one
// outlined group.
const ONYX_BAND_Y: i32 = 468;
const ONYX: Geo = Geo {
    w: 406,
    h: 498,
    overhang: ONYX_OVERHANG,
    picture_frame: Rect::new(304, -ONYX_OVERHANG, 58, 58),
    pane: Rect::new(9, 9, 250, 450),
    pin_rule_h: 8,
    pin_rule_down: 4,
    all_rule_y: 429,
    all_programs: Rect::new(ROW_X, 434, ROW_W, 23),
    search: Rect::new(8, ONYX_BAND_Y, 252, 22),
    clear: Rect::new(237, ONYX_BAND_Y + 1, 21, 20),
    shutdown: Rect::new(267, ONYX_BAND_Y, 52, 22),
    lock: Some(Rect::new(319, ONYX_BAND_Y, 53, 22)),
    shutdown_arrow: Rect::new(372, ONYX_BAND_Y, 22, 22),
    search_pane_w: 250,
    header_w: 238,
    result_w: 230,
    place_x: 267,
    place_w: 132,
    place_rule_x: 270,
    place_rule_w: 126,
    narrow_most: 8,
};

fn geo(p: &StartPanel) -> &'static Geo {
    match p.shape {
        Shape::Onyx => &ONYX,
        Shape::Glass | Shape::Blue => &GLASS,
    }
}

/// The panel's width at 100% text, before it narrows to fit a room.
pub fn width(p: &StartPanel) -> i32 {
    geo(p).w
}

/// How far the user picture stands above the panel's top; the Blue panel has none.
pub fn overhang(p: &StartPanel) -> i32 {
    match p.shape {
        Shape::Blue => 0,
        _ => geo(p).overhang,
    }
}

/// How much narrower `p`'s place rows are than the Glass panel's, so their arrows keep their
/// distance from the rows' right edge.
pub fn place_inset(p: &StartPanel) -> i32 {
    PLACE_W - geo(p).place_w
}

/// Whether `p` keeps its places and picture in Search mode, its results in the pane's width.
pub fn places_in_search(p: &StartPanel) -> bool {
    geo(p).search_pane_w == geo(p).pane.width
}

/// Where the parts go, in the layout's pixels (`scale` device pixels per
/// logical one). `spots` lists every spot shown, the clear button before
/// the field it sits in; `headers` are the result group headers (the
/// group's index) in Search mode, the jump list's header (0) in Jump mode.
/// `pane` is the white left pane, `jump_pane` the jump list's light one.
/// `rules` are the left pane's 1 px rules and the places' 2 px ones.
/// `picture` is the user picture's frame, in the modes that show it.
/// `tree_bar` is the tree's scroll bar when its rows overflow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub panel: Rect,
    pub canvas: Rect,
    pub pane: Rect,
    pub jump_pane: Option<Rect>,
    pub spots: Vec<(Spot, Rect)>,
    pub rules: Vec<Rect>,
    pub headers: Vec<(usize, Rect)>,
    pub picture: Option<Rect>,
    pub tree_bar: Option<Rect>,
    pub scale: i32,
}

impl Layout {
    pub fn scaled(&self, s: i32) -> Layout {
        let s = s.max(1);
        Layout {
            panel: self.panel.scaled(s),
            canvas: self.canvas.scaled(s),
            pane: self.pane.scaled(s),
            jump_pane: self.jump_pane.map(|r| r.scaled(s)),
            spots: self.spots.iter().map(|&(k, r)| (k, r.scaled(s))).collect(),
            rules: self.rules.iter().map(|r| r.scaled(s)).collect(),
            headers: self
                .headers
                .iter()
                .map(|&(g, r)| (g, r.scaled(s)))
                .collect(),
            picture: self.picture.map(|r| r.scaled(s)),
            tree_bar: self.tree_bar.map(|r| r.scaled(s)),
            scale: self.scale * s,
        }
    }

    pub fn rect(&self, s: Spot) -> Option<Rect> {
        self.spots.iter().find(|(k, _)| *k == s).map(|&(_, r)| r)
    }
}

pub fn hit(l: &Layout, x: i32, y: i32) -> Option<Spot> {
    l.spots
        .iter()
        .find(|(_, r)| r.contains(x, y))
        .map(|&(s, _)| s)
}

/// The Glass program row whose jump-list arrow holds `(x, y)`: the part of a row with a jump list
/// right of its split ([`SPLIT_X`]).
pub fn hit_arrow(p: &StartPanel, l: &Layout, x: i32, y: i32) -> Option<usize> {
    let Some(Spot::Program(i)) = hit(l, x, y) else {
        return None;
    };
    let r = l.rect(Spot::Program(i))?;
    let g = super::search::Grow {
        s: l.scale.max(1),
        u: p.text,
    };
    let split = r.x + g.len(SPLIT_X - shift(p));
    (p.shape == Shape::Glass && p.program(i)?.jump && x >= split).then_some(i)
}

/// How far the parts from All Programs down sit below their place in a
/// 476 tall panel: the pinned rows' rule, when there is one, less the program
/// rows taken off to fit [`StartPanel::room`].
fn grow(p: &StartPanel) -> i32 {
    pin_rule(p) - PROGRAM_H * rows_cut(p)
}

fn pin_rule(p: &StartPanel) -> i32 {
    if p.pinned.is_empty() || p.frequent.is_empty() {
        0
    } else {
        geo(p).pin_rule_h
    }
}

/// How many program rows come off the bottom of the list so the panel stands in
/// [`StartPanel::room`] at its text size; one row always stays.
fn rows_cut(p: &StartPanel) -> i32 {
    let Some((_, room)) = p.room else {
        return 0;
    };
    let tall = geo(p).h + pin_rule(p);
    let most = (geo(p).all_rule_y - PROGRAM_TOP) / PROGRAM_H - 1;
    (0..most)
        .find(|n| p.text.len(tall - n * PROGRAM_H) <= room)
        .unwrap_or(most)
}

/// The panel's height at 100% text with the most program rows taken off that still leaves its
/// places room at their closest pitch: what [`StartPanel::fit`] steps the text down to fit.
pub fn least_height(p: &StartPanel) -> i32 {
    let n = p.places.len() as i32;
    let rules = p.places.iter().skip(1).filter(|pl| pl.rule_before).count() as i32;
    let gap = PLACE_PITCH - PLACE_H;
    let g = geo(p);
    let places = PLACE_TOP + rules * PLACE_RULE_H + n * PLACE_PITCH_LEAST - gap - g.shutdown.y;
    let most = (g.all_rule_y - PROGRAM_TOP) / PROGRAM_H - 1;
    let cut = (0..=most)
        .rev()
        .find(|k| pin_rule(p) - k * PROGRAM_H >= places)
        .unwrap_or(0);
    g.h + pin_rule(p) - cut * PROGRAM_H
}

/// The places' pitch: 35, closer on a panel too short to stack them all above Shut down, but
/// never under 22; places that still do not fit are not shown.
fn place_pitch(p: &StartPanel) -> i32 {
    let n = p.places.len() as i32;
    let rules = p.places.iter().skip(1).filter(|pl| pl.rule_before).count() as i32;
    let gap = PLACE_PITCH - PLACE_H;
    let room = geo(p).shutdown.y + grow(p) - PLACE_TOP - rules * PLACE_RULE_H + gap;
    (room / n.max(1)).clamp(PLACE_PITCH_LEAST, PLACE_PITCH)
}

/// How far a closed-up place's text and arrow sit above their place in a 33 px row.
pub fn place_lift(p: &StartPanel) -> i32 {
    (PLACE_PITCH - place_pitch(p)) / 2
}

/// How much narrower the right column is so the panel stands in [`StartPanel::room`]'s width once
/// the text is down to 100%; never more than [`NARROW_MOST`], Onyx's 8.
pub fn narrow(p: &StartPanel) -> i32 {
    let Some((room, _)) = p.room else {
        return 0;
    };
    let g = geo(p);
    (g.w - p.text.within(room)).clamp(0, g.narrow_most)
}

/// How much narrower the left column is, and how far left everything right of it moves, so the
/// panel stands in [`StartPanel::room`]'s width once the right column is as narrow as it gets;
/// never more than [`SHIFT_MOST`].
pub fn shift(p: &StartPanel) -> i32 {
    let Some((room, _)) = p.room else {
        return 0;
    };
    let g = geo(p);
    (g.w - g.narrow_most - p.text.within(room)).clamp(0, SHIFT_MOST)
}

/// How much narrower the jump pane is so the Jump panel stands in [`StartPanel::room`]'s width;
/// the panel never gets narrower than the Home one.
fn jump_squeeze(p: &StartPanel) -> i32 {
    let Some((room, _)) = p.room else {
        return 0;
    };
    (JUMP_W - p.text.within(room)).clamp(0, JUMP_W - geo(p).w + narrow(p) + shift(p))
}

fn down(r: Rect, by: i32) -> Rect {
    Rect::new(r.x, r.y + by, r.width, r.height)
}

fn left(r: Rect, by: i32) -> Rect {
    Rect::new(r.x - by, r.y, r.width, r.height)
}

fn narrower(r: Rect, by: i32) -> Rect {
    Rect::new(r.x, r.y, r.width - by, r.height)
}

fn program_rows(p: &StartPanel) -> (Vec<Rect>, Option<Rect>) {
    let g = grow(p);
    let shift = shift(p);
    let at = geo(p);
    let bottom = at.all_rule_y + g;
    let mut y = PROGRAM_TOP;
    let mut rows = Vec::new();
    let mut rule = None;
    for i in 0..p.pinned.len() + p.frequent.len() {
        if i == p.pinned.len() && g > 0 {
            rule = Some(Rect::new(
                LEFT_RULE_X,
                y + at.pin_rule_down,
                LEFT_RULE_W - shift,
                RULE_H,
            ));
            y += at.pin_rule_h;
        }
        if y + PROGRAM_H > bottom {
            break;
        }
        rows.push(Rect::new(ROW_X, y, ROW_W - shift, PROGRAM_H));
        y += PROGRAM_H;
    }
    (rows, rule)
}

pub fn programs_shown(p: &StartPanel) -> usize {
    program_rows(p).0.len()
}

pub fn tree_capacity(p: &StartPanel) -> usize {
    ((geo(p).all_rule_y + grow(p) - TREE_TOP) / TREE_ROW_H).max(0) as usize
}

fn jump_pane(p: &StartPanel) -> Rect {
    let shift = shift(p);
    Rect::new(
        JUMP_PANE.x - shift,
        JUMP_PANE.y,
        JUMP_PANE.width - jump_squeeze(p) + shift,
        JUMP_PANE.height + grow(p),
    )
}

/// The jump sections shown: each section's index and the [`Spot::Jump`] indices of its rows that
/// show, a section with none left out. Short of room, rows come off the end of the first section
/// first, so the Tasks under Recent keep theirs, then off the end of the last.
pub fn jump_sections(p: &StartPanel) -> Vec<(usize, std::ops::Range<usize>)> {
    let room = jump_pane(p).bottom() - JUMP_HEADER_Y;
    let mut counts: Vec<usize> = p.jump.iter().map(|g| g.rows.len()).collect();
    let need = |counts: &[usize]| {
        let shown = counts.iter().filter(|&&n| n > 0);
        let sections = shown.clone().count() as i32;
        let rows: usize = shown.map(|n| n + 1).sum();
        rows as i32 * JUMP_ROW_H + (sections - 1).max(0) * JUMP_SECTION_GAP
    };
    while need(&counts) > room {
        let Some(last) = counts.iter().rposition(|&n| n > 0) else {
            break;
        };
        let first = counts.iter().position(|&n| n > 0).unwrap_or(last);
        counts[first.min(last)] -= 1;
    }
    let mut start = 0;
    let mut sections = Vec::new();
    for (g, (group, &n)) in p.jump.iter().zip(&counts).enumerate() {
        if n > 0 {
            sections.push((g, start..start + n));
        }
        start += group.rows.len();
    }
    sections
}

/// The [`Spot::Jump`] indices shown, top to bottom.
pub fn jumps_shown(p: &StartPanel) -> impl Iterator<Item = usize> {
    jump_sections(p).into_iter().flat_map(|(_, rows)| rows)
}

type Placed = Vec<(Spot, Rect)>;

/// The Search mode's result headers (each group's index) and rows at 100% text, down to the rule
/// over See more results; rows past it are not shown.
fn results_placed(p: &StartPanel) -> (Vec<(usize, Rect)>, Placed) {
    let at = geo(p);
    let shift = shift(p);
    let result_narrow = if places_in_search(p) { 0 } else { narrow(p) };
    let bottom = at.all_rule_y + grow(p);
    let mut headers = Vec::new();
    let mut rows = Vec::new();
    let mut y = RESULTS_TOP;
    'groups: for (gi, grp) in p.results.iter().enumerate() {
        if grp.rows.is_empty() {
            continue;
        }
        if y + HEADER_H > bottom {
            break;
        }
        headers.push((
            gi,
            Rect::new(HEADER_X, y, at.header_w - result_narrow - shift, HEADER_H),
        ));
        y += HEADER_H;
        for ri in 0..grp.rows.len() {
            if y + RESULT_H > bottom {
                break 'groups;
            }
            let r = Rect::new(RESULT_X, y, at.result_w - result_narrow - shift, RESULT_H);
            rows.push((Spot::Result(gi, ri), r));
            y += RESULT_H;
        }
        y += GROUP_GAP;
    }
    (headers, rows)
}

/// The [`Spot::Result`]s shown in Search mode, top to bottom.
pub fn results_shown(p: &StartPanel) -> impl Iterator<Item = Spot> {
    results_placed(p).1.into_iter().map(|(s, _)| s)
}

/// Where the parts go at the panel's text size: the 100% layout with every rect grown
/// ([`crate::theme::TextUnits::rect`]). Rules keep their thickness, the tree's bar grows by
/// [`crate::theme::TextUnits::small`] at the rows' right, and the user picture's frame keeps its
/// size, centred where the grown frame would be.
pub fn layout(p: &StartPanel) -> Layout {
    let l = match p.shape {
        Shape::Glass | Shape::Onyx => layout_100(p),
        Shape::Blue => super::bluelayout::layout_100(p),
    };
    let u = p.text;
    if u.is_one() {
        return l;
    }
    let kept = |r: Rect| {
        let mid = u.len(r.x + r.width / 2);
        Rect::new(mid - r.width / 2, r.y, r.width, r.height)
    };
    let tree_bar = l.tree_bar.map(|r| {
        let g = u.rect(r);
        let w = u.small() * r.width;
        Rect::new(g.right() - w, g.y, w, g.height)
    });
    let spots = l
        .spots
        .iter()
        .map(|&(k, r)| {
            let g = match k {
                Spot::Picture => kept(r),
                _ => u.rect(r),
            };
            match (k, tree_bar) {
                (Spot::Tree(_), Some(bar)) => (k, Rect::new(g.x, g.y, bar.x - g.x, g.height)),
                _ => (k, g),
            }
        })
        .collect();
    let rules = l
        .rules
        .iter()
        .map(|&r| {
            let g = u.rect(r);
            Rect::new(g.x, u.len(r.y), g.width, r.height)
        })
        .collect();
    let panel = u.rect(l.panel);
    let picture = l.picture.map(kept);
    Layout {
        panel,
        canvas: picture.map_or(panel, |r| panel.union(&r)),
        pane: u.rect(l.pane),
        jump_pane: l.jump_pane.map(|r| u.rect(r)),
        spots,
        rules,
        headers: l.headers.iter().map(|&(g, r)| (g, u.rect(r))).collect(),
        picture,
        tree_bar,
        scale: l.scale,
    }
}

fn layout_100(p: &StartPanel) -> Layout {
    let g = grow(p);
    let mode = p.mode();
    let squeeze = jump_squeeze(p);
    let narrow = narrow(p);
    let shift = shift(p);
    let at = geo(p);
    // Results wider than the pane leave the right column; in a pane that keeps its width they
    // keep it too.
    let wide = !places_in_search(p);
    let result_narrow = if wide { narrow } else { 0 };
    let panel = Rect::new(
        0,
        0,
        if let Mode::Jump(_) = mode {
            JUMP_W - squeeze
        } else {
            at.w - narrow - shift
        },
        at.h + g,
    );
    let pane_w = match mode {
        Mode::Search => at.search_pane_w - result_narrow - shift,
        Mode::Jump(_) => JUMP_PANE_W - squeeze,
        Mode::Home | Mode::Programs => at.pane.width - shift,
    };
    let pane = Rect::new(at.pane.x, at.pane.y, pane_w, at.pane.height + g);
    let mut spots = Vec::new();
    let mut rules = Vec::new();
    let mut headers = Vec::new();
    let mut tree_bar = None;
    let all_rule = Rect::new(LEFT_RULE_X, at.all_rule_y + g, LEFT_RULE_W - shift, RULE_H);

    match mode {
        Mode::Home | Mode::Jump(_) => {
            let (rows, rule) = program_rows(p);
            spots.extend(
                rows.into_iter()
                    .enumerate()
                    .map(|(i, r)| (Spot::Program(i), r)),
            );
            rules.extend(rule);
            rules.push(all_rule);
            spots.push((Spot::AllPrograms, down(narrower(at.all_programs, shift), g)));
        }
        Mode::Programs => {
            let rows = p.tree_rows();
            let cap = tree_capacity(p);
            let w = if rows.len() > cap {
                tree_bar = Some(Rect::new(
                    TREE_BAR_X - shift,
                    TREE_TOP,
                    TREE_BAR_W,
                    cap as i32 * TREE_ROW_H,
                ));
                TREE_BAR_X - shift - ROW_X
            } else {
                ROW_W - shift
            };
            let shown = rows.iter().skip(p.tree_top).take(cap);
            spots.extend(shown.enumerate().map(|(k, &i)| {
                let y = TREE_TOP + k as i32 * TREE_ROW_H;
                (Spot::Tree(i), Rect::new(ROW_X, y, w, TREE_ROW_H))
            }));
            rules.push(all_rule);
            spots.push((Spot::AllPrograms, down(narrower(at.all_programs, shift), g)));
        }
        Mode::Search => {
            let (heads, rows) = results_placed(p);
            headers.extend(heads);
            spots.extend(rows);
            // The rule and See more results keep their inset from the pane's right edge as the
            // pane widens.
            let widened = pane_w - (at.pane.width - shift);
            rules.push(Rect::new(
                all_rule.x,
                all_rule.y,
                all_rule.width + widened,
                RULE_H,
            ));
            let see_more = down(narrower(at.all_programs, shift - widened), g);
            spots.push((Spot::SeeMore, see_more));
        }
    }

    if !p.query().is_empty() {
        spots.push((Spot::Clear, down(left(at.clear, shift), g)));
    }
    spots.push((Spot::Search, down(narrower(at.search, shift), g)));

    let mut picture = None;
    let mut jump = None;
    match mode {
        Mode::Search if wide => {}
        Mode::Home | Mode::Programs | Mode::Search => {
            let mut y = PLACE_TOP;
            let pitch = place_pitch(p);
            let h = pitch - (PLACE_PITCH - PLACE_H);
            for (i, place) in p.places.iter().enumerate() {
                let rule = place.rule_before && i > 0;
                let top = if rule { y + PLACE_RULE_H } else { y };
                if top + h > at.shutdown.y + g {
                    break;
                }
                if rule {
                    let w = at.place_rule_w - narrow;
                    rules.push(Rect::new(at.place_rule_x - shift, y, w, PLACE_RULE_LINE));
                }
                spots.push((
                    Spot::Place(i),
                    Rect::new(at.place_x - shift, top, at.place_w - narrow, h),
                ));
                y = top + pitch;
            }
            let pf = at.picture_frame;
            let frame = Rect::new(pf.x - narrow / 2 - shift, pf.y, pf.width, pf.height);
            picture = Some(frame);
            spots.push((Spot::Picture, frame));
        }
        Mode::Jump(_) => {
            let jp = jump_pane(p);
            jump = Some(jp);
            let row_w = JUMP_ROW_W - squeeze + shift;
            let row = |y| Rect::new(JUMP_X - shift, y, row_w, JUMP_ROW_H);
            let mut y = JUMP_HEADER_Y;
            for (g, rows) in jump_sections(p) {
                headers.push((g, row(y)));
                y += JUMP_ROW_H;
                for k in rows {
                    spots.push((Spot::Jump(k), row(y)));
                    y += JUMP_ROW_H;
                }
                y += JUMP_SECTION_GAP;
            }
        }
    }
    spots.push((Spot::Shutdown, down(left(at.shutdown, shift), g)));
    if let Some(lock) = at.lock {
        spots.push((Spot::Lock, down(left(lock, shift), g)));
    }
    spots.push((Spot::ShutdownArrow, down(left(at.shutdown_arrow, shift), g)));

    let canvas = picture.map_or(panel, |r| panel.union(&r));
    Layout {
        panel,
        canvas,
        pane,
        jump_pane: jump,
        spots,
        rules,
        headers,
        picture,
        tree_bar,
        scale: 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::startpanel::tests::{place, prow, row, section};
    use crate::startpanel::{Key, ResultGroup, TreeRow};
    use crate::textedit::EditKey;
    use crate::theme::TextUnits;

    #[test]
    fn only_the_part_of_a_jump_row_right_of_its_split_is_its_arrow() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", true), prow("Paint", false)];
        let l = layout(&p);
        assert_eq!(hit_arrow(&p, &l, 229, 20), Some(0));
        assert_eq!(hit_arrow(&p, &l, 256, 20), Some(0));
        assert_eq!(hit_arrow(&p, &l, 228, 20), None, "left of the split");
        assert_eq!(hit_arrow(&p, &l, 240, 60), None, "a row with no jump list");
        p.text = TextUnits::new(22, 11);
        let l = layout(&p);
        assert_eq!(
            hit_arrow(&p, &l, 458, 40),
            Some(0),
            "the split grows with the text"
        );
        assert_eq!(hit_arrow(&p, &l, 457, 40), None);
        p.text = TextUnits::default();
        p.shape = Shape::Blue;
        let l = layout(&p);
        let r = l.rect(Spot::Program(0)).unwrap();
        assert_eq!(
            hit_arrow(&p, &l, r.right() - 1, r.y + 1),
            None,
            "Blue has no jump lists"
        );
    }

    #[test]
    fn home_puts_the_pane_rows_and_buttons_where_the_design_says() {
        let mut p = StartPanel::new();
        p.frequent = (0..9).map(|k| prow(&format!("App {k}"), false)).collect();
        let l = layout(&p);
        assert_eq!(l.panel, Rect::new(0, 0, W, H));
        assert_eq!(l.pane, Rect::new(9, 9, 250, 458));
        assert_eq!(l.rect(Spot::Program(0)), Some(Rect::new(11, 10, 246, 38)));
        assert_eq!(l.rect(Spot::Program(1)), Some(Rect::new(11, 48, 246, 38)));
        assert_eq!(l.rect(Spot::AllPrograms), Some(Rect::new(11, 395, 246, 23)));
        assert_eq!(l.rect(Spot::Search), Some(Rect::new(21, 434, 222, 22)));
        assert_eq!(
            l.rect(Spot::Clear),
            None,
            "no clear button on an empty field"
        );
        assert_eq!(l.rect(Spot::Shutdown), Some(Rect::new(267, 434, 72, 22)));
        assert_eq!(
            l.rect(Spot::ShutdownArrow),
            Some(Rect::new(339, 434, 22, 22))
        );
        assert_eq!(
            l.rules,
            [Rect::new(20, 391, 232, 1)],
            "the rule over All Programs"
        );
        let pic = l.picture.expect("Home shows the picture");
        assert_eq!(pic, Rect::new(304, -OVERHANG, 64, 62));
        assert_eq!(
            l.canvas,
            Rect::new(0, -OVERHANG, W, H + OVERHANG),
            "the canvas is the panel and the picture above it: no shadow"
        );
    }

    #[test]
    fn ten_program_rows_fit_and_a_pinned_rule_grows_the_panel_by_four() {
        let mut p = StartPanel::new();
        p.frequent = (0..12).map(|k| prow(&format!("App {k}"), false)).collect();
        assert_eq!(programs_shown(&p), 10);
        assert_eq!(layout(&p).rect(Spot::Program(10)), None);
        p.pinned = vec![prow("Explorer", false)];
        let l = layout(&p);
        assert_eq!(l.panel.height, H + 4);
        assert_eq!(l.rect(Spot::Program(1)), Some(Rect::new(11, 52, 246, 38)));
        assert_eq!(l.rules[0], Rect::new(20, 50, 232, 1), "the pinned rule");
        assert_eq!(l.rect(Spot::Search), Some(Rect::new(21, 438, 222, 22)));
        assert_eq!(l.rect(Spot::AllPrograms), Some(Rect::new(11, 399, 246, 23)));
        assert_eq!(l.pane.bottom(), 471, "the pane grows with the panel");
        assert_eq!(programs_shown(&p), 10);
    }

    #[test]
    fn a_short_room_takes_program_rows_off_and_moves_the_bottom_up() {
        let mut p = StartPanel::new();
        p.frequent = (0..12).map(|k| prow(&format!("App {k}"), false)).collect();
        p.room = Some((1024, H - 1));
        let l = layout(&p);
        assert_eq!(l.panel.height, H - PROGRAM_H, "a whole row comes off");
        assert_eq!(programs_shown(&p), 9);
        assert_eq!(l.rect(Spot::AllPrograms), Some(Rect::new(11, 357, 246, 23)));
        assert_eq!(l.rect(Spot::Search), Some(Rect::new(21, 396, 222, 22)));
        assert_eq!(l.rect(Spot::Shutdown), Some(Rect::new(267, 396, 72, 22)));
        assert_eq!(l.pane.bottom(), 429, "the pane ends with the panel");
        assert_eq!(tree_capacity(&p), 18);

        p.text = TextUnits::new(22, 11);
        p.room = Some((1024, 700));
        let l = layout(&p);
        assert_eq!(
            (l.panel.height, programs_shown(&p)),
            (2 * (H - 4 * PROGRAM_H), 6),
            "at 200% four rows come off a 700 px room"
        );
        assert_eq!(
            l.picture.unwrap().y,
            -OVERHANG,
            "the picture keeps its overhang"
        );

        p.room = Some((1024, 10));
        assert_eq!(programs_shown(&p), 1, "one row always stays");
    }

    fn ten_places() -> Vec<crate::startpanel::PlaceRow> {
        let mut v: Vec<_> = (0..10).map(|k| place(&format!("Place {k}"))).collect();
        v[4].rule_before = true;
        v[7].rule_before = true;
        v
    }

    #[test]
    fn on_a_short_room_the_places_close_up_to_22_px_and_all_ten_show() {
        let mut p = StartPanel::new();
        p.frequent = (0..12).map(|k| prow(&format!("App {k}"), false)).collect();
        p.places = ten_places();
        assert_eq!(place_lift(&p), 0);
        assert_eq!(l_place(&p, 9), Some(Rect::new(266, 365, 138, 33)));

        p.room = Some((1024, 340));
        let l = layout(&p);
        let shutdown = l.rect(Spot::Shutdown).unwrap();
        assert_eq!(shutdown.y, 434 - 4 * PROGRAM_H);
        assert_eq!(place_pitch(&p), 23);
        assert_eq!(
            place_lift(&p),
            6,
            "text and arrow move up into the 21 px row"
        );
        assert_eq!(l.rect(Spot::Place(1)), Some(Rect::new(266, 67, 138, 21)));
        let last = l.rect(Spot::Place(9)).expect("all ten places show");
        assert!(last.bottom() <= shutdown.y, "{last:?} above {shutdown:?}");
        assert!(l.rules.contains(&Rect::new(274, 136, 124, 2)));

        p.room = Some((1024, 10));
        assert_eq!(place_pitch(&p), PLACE_PITCH_LEAST);
        let l = layout(&p);
        let shown = (0..10)
            .filter(|&i| l.rect(Spot::Place(i)).is_some())
            .count();
        assert!(shown < 10, "places that do not fit at 22 px are left out");
        assert!(
            l.rect(Spot::Place(shown - 1)).unwrap().bottom() <= l.rect(Spot::Shutdown).unwrap().y
        );
    }

    #[test]
    fn a_short_room_steps_the_text_down_until_every_place_shows() {
        let mut p = StartPanel::new();
        p.frequent = (0..12).map(|k| prow(&format!("App {k}"), false)).collect();
        p.places = ten_places();
        let two = TextUnits::new(22, 11);
        p.fit(two, (1920, 1000));
        assert_eq!(p.text, two, "room enough");
        for room in [600, 500, 400] {
            p.fit(two, (1920, room));
            let l = layout(&p);
            assert!(p.text != two, "{room} px: the text steps down");
            assert!(l.panel.height <= room, "{room} px: {:?}", l.panel);
            assert!(
                (0..10).all(|i| l.rect(Spot::Place(i)).is_some()),
                "{room} px: every place shows at {:?}",
                p.text
            );
            p.text = TextUnits::new(p.text.px(11) + 1, 11);
            let l = layout(&p);
            assert!(
                (0..10).any(|i| l.rect(Spot::Place(i)).is_none()) || l.panel.height > room,
                "{room} px: one px more and something gives"
            );
        }
        p.fit(two, (1920, 300));
        assert!(p.text.is_one(), "never under 100%");
    }

    fn l_place(p: &StartPanel, i: usize) -> Option<Rect> {
        layout(p).rect(Spot::Place(i))
    }

    #[test]
    fn a_narrow_room_steps_the_text_size_down_and_narrows_the_jump_pane() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", true)];
        p.places = ten_places();
        p.jump = vec![section("Recent", &["a.txt"])];
        let two = TextUnits::new(22, 11);
        p.fit(two, (1920, 1080));
        assert_eq!(p.text, two, "room enough");
        assert_eq!(layout(&p).panel.width, 2 * W);

        p.fit(two, (800, 700));
        assert_eq!(p.text, TextUnits::new(21, 11));
        assert!(layout(&p).panel.width <= 800);
        p.set_mode(Mode::Jump(0));
        let l = layout(&p);
        assert!(l.panel.width <= 800, "{:?}", l.panel);
        assert_eq!(l.pane.right(), l.jump_pane.unwrap().right());
        assert_eq!(
            l.rect(Spot::Jump(0)).unwrap().right(),
            l.headers[0].1.right()
        );

        p.fit(TextUnits::ONE, (450, 600));
        let l = layout(&p);
        assert_eq!(l.panel.width, 450);
        assert_eq!(l.jump_pane, Some(Rect::new(259, 9, 223 - 41, 413)));
        assert_eq!(
            l.rect(Spot::Jump(0)),
            Some(Rect::new(274, 34, 204 - 41, 22))
        );

        p.fit(TextUnits::ONE, (300, 600));
        let jump_w = layout(&p).panel.width;
        p.set_mode(Mode::Home);
        assert_eq!(
            jump_w,
            layout(&p).panel.width,
            "never narrower than the Home panel"
        );
    }

    #[test]
    fn a_room_under_371_narrows_the_left_column_and_moves_the_right_one_in() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", false)];
        p.places = ten_places();
        p.jump = vec![section("Recent", &["a.txt"])];

        p.fit(TextUnits::ONE, (371, 600));
        let l = layout(&p);
        assert_eq!(l.panel.width, 371);
        assert_eq!(l.pane.width, 250, "the left column keeps its width at 371");
        assert_eq!(l.rect(Spot::ShutdownArrow).unwrap().right(), 361);

        p.fit(TextUnits::ONE, (360, 600));
        let l = layout(&p);
        assert_eq!(l.panel.width, 360);
        assert_eq!(l.pane.right(), 248);
        assert_eq!(l.rect(Spot::Program(0)).unwrap().width, 235);
        assert_eq!(l.rect(Spot::Search).unwrap().width, 211);
        assert_eq!(l.rect(Spot::Place(0)).unwrap().x, 255);
        assert_eq!(l.rect(Spot::Shutdown).unwrap().x, 256);
        assert_eq!(l.rect(Spot::ShutdownArrow).unwrap().right(), 350);

        p.fit(TextUnits::ONE, (320, 600));
        let l = layout(&p);
        assert_eq!(l.panel.width, 320);
        assert_eq!(l.pane, Rect::new(9, 9, 199, 458));
        assert_eq!(l.rect(Spot::Program(0)), Some(Rect::new(11, 10, 195, 38)));
        assert_eq!(l.rect(Spot::AllPrograms), Some(Rect::new(11, 395, 195, 23)));
        assert_eq!(l.rect(Spot::Search), Some(Rect::new(21, 434, 171, 22)));
        assert_eq!(
            l.rules[0],
            Rect::new(20, 391, 181, 1),
            "the rule over All Programs"
        );
        let place = l.rect(Spot::Place(0)).unwrap();
        assert_eq!(
            (place.x, place.right()),
            (215, 313),
            "7 px short of the edge"
        );
        let rule = l.rules.iter().find(|r| r.x > l.pane.right()).unwrap();
        assert_eq!((rule.x, rule.width), (223, 84));
        assert_eq!(l.picture, Some(Rect::new(233, -OVERHANG, 64, 62)));
        assert_eq!(l.rect(Spot::Shutdown), Some(Rect::new(216, 434, 72, 22)));
        assert_eq!(
            l.rect(Spot::ShutdownArrow).unwrap().right(),
            310,
            "Shut down's arrow stays 10 px from the edge"
        );
        assert_eq!(l.canvas.right(), 320);

        p.tree = (0..40)
            .map(|k| TreeRow::App {
                name: format!("App {k}"),
                icon: None,
                depth: 0,
            })
            .collect();
        p.set_mode(Mode::Programs);
        let l = layout(&p);
        assert_eq!(l.tree_bar.unwrap().right(), l.pane.right() - 1);
        assert_eq!(l.rect(Spot::Tree(0)).unwrap().right(), 191);

        p.set_mode(Mode::Jump(0));
        let l = layout(&p);
        assert_eq!(l.panel.width, 320);
        assert_eq!(l.jump_pane, Some(Rect::new(208, 9, 103, 413)));
        assert_eq!(l.headers[0].1, Rect::new(223, 12, 84, 22));

        p.set_mode(Mode::Home);
        p.key(Key::Char(EditKey::Insert("n".into())));
        p.results = vec![ResultGroup {
            title: "Programs".into(),
            rows: vec![row("Notepad")],
        }];
        let l = layout(&p);
        assert_eq!(l.panel.width, 320);
        assert_eq!(l.pane.right(), 311);
        assert_eq!(l.headers[0].1.right(), 301);
        assert_eq!(l.rect(Spot::Result(0, 0)).unwrap().right(), 305);
        let (clear, field) = (l.rect(Spot::Clear).unwrap(), l.rect(Spot::Search).unwrap());
        assert_eq!(
            field.right() - clear.right(),
            2,
            "the clear button keeps its place in the field"
        );

        p.fit(TextUnits::ONE, (280, 600));
        assert_eq!(layout(&p).panel.width, 320, "never past 320");
    }

    #[test]
    fn a_room_narrower_than_the_panel_at_100_percent_narrows_the_right_column() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", false)];
        p.places = ten_places();
        p.jump = vec![section("Recent", &["a.txt"])];
        p.fit(TextUnits::new(22, 11), (400, 300));
        assert!(p.text.is_one(), "the text steps down first");
        let l = layout(&p);
        assert_eq!(l.panel.width, 400);
        let place = l.rect(Spot::Place(0)).unwrap();
        assert_eq!((place.x, place.width), (266, 127), "7 px short of the edge");
        let rule = l.rules.iter().find(|r| r.x == 274).unwrap();
        assert_eq!(rule.width, 113);
        assert_eq!(l.picture, Some(Rect::new(299, -OVERHANG, 64, 62)));
        assert_eq!(l.canvas.right(), 400, "the picture stays inside");
        assert_eq!(
            l.rect(Spot::ShutdownArrow).unwrap().right(),
            361,
            "Shut down stays put"
        );

        p.set_mode(Mode::Jump(0));
        let l = layout(&p);
        assert_eq!(l.panel.width, 400);
        assert_eq!(l.jump_pane.unwrap().right(), 391);

        p.set_mode(Mode::Home);
        p.key(Key::Char(EditKey::Insert("n".into())));
        p.results = vec![ResultGroup {
            title: "Programs".into(),
            rows: vec![row("Notepad")],
        }];
        let l = layout(&p);
        assert_eq!(p.mode(), Mode::Search);
        assert_eq!(l.panel.width, 400);
        assert_eq!(l.pane.right(), 391);
        assert_eq!(l.headers[0].1.right(), 381);
        assert_eq!(l.rect(Spot::Result(0, 0)).unwrap().right(), 385);
    }

    #[test]
    fn places_stack_at_a_35_px_pitch_with_3_px_for_a_rule() {
        let mut p = StartPanel::new();
        p.places = ["user", "Documents", "Pictures", "Music", "Computer"]
            .map(place)
            .to_vec();
        p.places[4].rule_before = true;
        let l = layout(&p);
        assert_eq!(l.rect(Spot::Place(0)), Some(Rect::new(266, 44, 138, 33)));
        assert_eq!(l.rect(Spot::Place(3)), Some(Rect::new(266, 149, 138, 33)));
        assert_eq!(l.rect(Spot::Place(4)), Some(Rect::new(266, 187, 138, 33)));
        assert!(l.rules.contains(&Rect::new(274, 184, 124, 2)));
    }

    #[test]
    fn search_mode_widens_the_pane_and_hides_the_places() {
        let mut p = StartPanel::new();
        p.places = vec![place("Documents")];
        p.key(Key::Char(EditKey::Insert("x".into())));
        p.set_results(vec![
            ResultGroup {
                title: "Programs (2)".into(),
                rows: vec![row("Xterm"), row("Xed")],
            },
            ResultGroup {
                title: "Files (1)".into(),
                rows: vec![row("x.txt")],
            },
        ]);
        let l = layout(&p);
        assert_eq!(l.pane.right(), 402);
        assert_eq!(l.rect(Spot::Place(0)), None);
        assert_eq!(l.picture, None);
        assert_eq!(l.rect(Spot::AllPrograms), None);
        assert_eq!(l.rect(Spot::SeeMore), Some(Rect::new(11, 395, 389, 23)));
        assert!(
            l.rules.contains(&Rect::new(20, 391, 375, 1)),
            "a rule over See more results"
        );
        assert_eq!(l.headers[0], (0, Rect::new(17, 26, 375, 21)));
        assert_eq!(l.rect(Spot::Result(0, 0)), Some(Rect::new(25, 47, 371, 21)));
        assert_eq!(l.headers[1], (1, Rect::new(17, 100, 375, 21)));
        assert_eq!(
            l.rect(Spot::Result(1, 0)),
            Some(Rect::new(25, 121, 371, 21))
        );
        let clear = l.rect(Spot::Clear).expect("a clear button once typed");
        assert_eq!(hit(&l, clear.x + 2, clear.y + 2), Some(Spot::Clear));
        assert_eq!(l.rect(Spot::Shutdown), Some(Rect::new(267, 434, 72, 22)));
    }

    #[test]
    fn the_rule_and_see_more_results_span_the_results_in_any_room() {
        let mut p = StartPanel::new();
        p.key(Key::Char(EditKey::Insert("x".into())));
        p.set_results(vec![ResultGroup {
            title: "Programs (1)".into(),
            rows: vec![row("Xterm")],
        }]);
        for (room, right) in [(None, 395), (Some((340, 1000)), 324)] {
            p.room = room;
            let l = layout(&p);
            let rule = *l.rules.last().expect("a rule over See more results");
            assert_eq!(rule, Rect::new(20, 391, right - 20, 1), "in {room:?}");
            assert_eq!(rule.right(), l.pane.right() - 7, "in {room:?}");
            let header = l.headers[0].1;
            assert!(rule.right() > header.right(), "in {room:?}");
            let see_more = l.rect(Spot::SeeMore).expect("See more results");
            assert_eq!(see_more.right(), rule.right() + 5, "in {room:?}");
        }
    }

    #[test]
    fn results_stop_above_the_rule_over_see_more_results() {
        let mut p = StartPanel::new();
        p.key(Key::Char(EditKey::Insert("a".into())));
        let full = || ResultGroup {
            title: "G".into(),
            rows: (0..8).map(|k| row(&format!("r{k}"))).collect(),
        };
        p.set_results(vec![full(), full()]);
        let l = layout(&p);
        let shown: Vec<Rect> = (0..8).filter_map(|k| l.rect(Spot::Result(1, k))).collect();
        assert_eq!(shown.len(), 6, "the second group shows six rows");
        assert_eq!(shown.last().map(|r| r.bottom()), Some(373));
        assert_eq!(l.rect(Spot::SeeMore).map(|r| r.y), Some(395));
    }

    #[test]
    fn jump_mode_widens_the_panel_and_lists_the_jump_rows_in_their_pane() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", true)];
        p.places = vec![place("Documents")];
        p.jump = vec![section("Recent", &["a.txt", "b.txt"])];
        p.set_mode(Mode::Jump(0));
        let l = layout(&p);
        assert_eq!(l.panel.width, JUMP_W);
        assert_eq!(l.pane, Rect::new(9, 9, 473, 458));
        assert_eq!(l.jump_pane, Some(Rect::new(259, 9, 223, 413)));
        assert_eq!(l.headers, [(0, Rect::new(274, 12, 204, 22))]);
        assert_eq!(l.rect(Spot::Jump(1)), Some(Rect::new(274, 56, 204, 22)));
        assert_eq!(l.rect(Spot::Place(0)), None);
        assert_eq!(l.picture, None);
        assert!(l.rect(Spot::Program(0)).is_some(), "the programs stay");
        assert!(l.rect(Spot::Shutdown).is_some());
    }

    #[test]
    fn tasks_stand_under_their_own_title_below_the_recent_files() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Mail", true)];
        p.jump = vec![
            section("Recent", &["a.eml", "b.eml"]),
            section("Tasks", &["Write Message"]),
        ];
        p.set_mode(Mode::Jump(0));
        let l = layout(&p);
        assert_eq!(
            l.headers,
            [
                (0, Rect::new(274, 12, 204, 22)),
                (1, Rect::new(274, 12 + 3 * 22 + JUMP_SECTION_GAP, 204, 22))
            ]
        );
        let task = l.rect(Spot::Jump(2)).expect("the task shows");
        assert_eq!(task.y, l.headers[1].1.bottom());
        p.jump[0].rows.clear();
        let l = layout(&p);
        assert_eq!(
            l.headers,
            [(1, Rect::new(274, 12, 204, 22))],
            "an empty section takes no title"
        );
        assert_eq!(l.rect(Spot::Jump(0)), Some(Rect::new(274, 34, 204, 22)));
    }

    #[test]
    fn a_short_jump_pane_cuts_recent_files_before_tasks() {
        let names: Vec<String> = (0..30).map(|k| format!("{k}.txt")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Mail", true)];
        p.jump = vec![
            section("Recent", &names[..10]),
            section("Tasks", &["One", "Two", "Three"]),
        ];
        p.set_mode(Mode::Jump(0));
        let fits = |p: &StartPanel| {
            let l = layout(p);
            let pane = l.jump_pane.unwrap();
            let last = l.spots.iter().rfind(|(s, _)| matches!(s, Spot::Jump(_)));
            last.is_none_or(|(_, r)| r.bottom() <= pane.bottom())
        };
        assert_eq!(
            jump_sections(&p),
            [(0, 0..10), (1, 10..13)],
            "everything fits at 100%"
        );
        p.jump[0] = section("Recent", &names);
        let cut = jump_sections(&p);
        assert_eq!(cut[1], (1, 30..33), "every task stays");
        assert!(cut[0].1.len() < 30 && cut[0].1.start == 0, "{cut:?}");
        assert!(fits(&p));
        assert_eq!(
            jumps_shown(&p).collect::<Vec<_>>(),
            (cut[0].1.clone()).chain(30..33).collect::<Vec<_>>()
        );
        p.jump[1] = section("Tasks", &names);
        let cut = jump_sections(&p);
        assert_eq!(cut.len(), 1, "no recent file left: {cut:?}");
        assert_eq!(cut[0].0, 1);
        assert!(fits(&p));
    }

    #[test]
    fn the_tree_shows_a_window_of_19_px_rows_with_a_bar_when_long() {
        let mut p = StartPanel::new();
        p.tree = (0..25)
            .map(|k| TreeRow::App {
                name: format!("App {k}"),
                icon: None,
                depth: 0,
            })
            .collect();
        p.set_mode(Mode::Programs);
        assert_eq!(tree_capacity(&p), 20);
        p.tree_top = 3;
        let l = layout(&p);
        assert_eq!(l.rect(Spot::Tree(3)), Some(Rect::new(11, 10, 231, 19)));
        assert_eq!(l.rect(Spot::Tree(22)), Some(Rect::new(11, 371, 231, 19)));
        assert_eq!(l.rect(Spot::Tree(2)), None);
        assert_eq!(l.rect(Spot::Tree(23)), None);
        assert_eq!(l.tree_bar, Some(Rect::new(242, 10, 16, 380)));
        assert!(l.rect(Spot::Program(0)).is_none());
        assert!(l.rect(Spot::AllPrograms).is_some(), "Back");
    }

    #[test]
    fn scaled_doubles_every_rect_and_hit_finds_spots() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", false)];
        let l = layout(&p);
        let s = l.scaled(2);
        assert_eq!(s.scale, 2);
        assert_eq!(s.panel, l.panel.scaled(2));
        assert_eq!(s.canvas, l.canvas.scaled(2));
        assert_eq!(s.rect(Spot::Program(0)), Some(Rect::new(22, 20, 492, 76)));
        assert_eq!(hit(&s, 30, 30), Some(Spot::Program(0)));
        assert_eq!(hit(&l, 30, 30), Some(Spot::Program(0)));
        assert_eq!(hit(&l, 330, 0), Some(Spot::Picture));
        assert_eq!(hit(&l, 2, 2), None, "the glass edge");
    }

    /// At 200% every part's rect doubles and as many rows show; the rules keep their pixel, the
    /// picture's frame its 64x62 centred where the doubled frame would be.
    #[test]
    fn at_200_percent_the_panel_grows_and_its_rules_and_picture_keep_their_size() {
        let mut p = StartPanel::new();
        p.frequent = (0..12).map(|k| prow(&format!("App {k}"), false)).collect();
        p.text = TextUnits::new(22, 11);
        let l = layout(&p);
        assert_eq!(l.panel, Rect::new(0, 0, 2 * W, 2 * H));
        assert_eq!(l.pane, Rect::new(18, 18, 500, 916));
        assert_eq!(l.rect(Spot::Program(1)), Some(Rect::new(22, 96, 492, 76)));
        assert_eq!(l.rect(Spot::Search), Some(Rect::new(42, 868, 444, 44)));
        assert_eq!(l.rect(Spot::Shutdown), Some(Rect::new(534, 868, 144, 44)));
        assert_eq!(programs_shown(&p), 10);
        assert_eq!(l.rules, [Rect::new(40, 782, 464, 1)], "a pixel thick");
        let frame = Rect::new(640, -OVERHANG, 64, 62);
        assert_eq!(l.picture, Some(frame));
        assert_eq!(l.rect(Spot::Picture), Some(frame));
        assert_eq!(l.canvas, Rect::new(0, -OVERHANG, 2 * W, 2 * H + OVERHANG));
        assert_eq!(hit(&l, 30, 100), Some(Spot::Program(1)));
    }

    /// The tree's bar doubles to 32 px at the grown rows' right, and the rows reach it.
    #[test]
    fn at_200_percent_the_tree_bar_doubles_its_width() {
        let mut p = StartPanel::new();
        p.tree = (0..25)
            .map(|k| TreeRow::App {
                name: format!("App {k}"),
                icon: None,
                depth: 0,
            })
            .collect();
        p.set_mode(Mode::Programs);
        p.text = TextUnits::new(22, 11);
        assert_eq!(tree_capacity(&p), 20);
        let l = layout(&p);
        assert_eq!(l.tree_bar, Some(Rect::new(484, 20, 32, 760)));
        assert_eq!(l.rect(Spot::Tree(1)), Some(Rect::new(22, 58, 462, 38)));
        p.text = TextUnits::new(19, 11);
        assert_eq!(layout(&p).tree_bar.unwrap().width, 16, "175% keeps 16 px");
    }

    fn onyx(pinned: usize, frequent: usize) -> StartPanel {
        let mut p = StartPanel::new();
        p.shape = Shape::Onyx;
        p.pinned = (0..pinned)
            .map(|k| prow(&format!("Pin {k}"), false))
            .collect();
        p.frequent = (0..frequent)
            .map(|k| prow(&format!("App {k}"), false))
            .collect();
        p.places = (0..4).map(|k| place(&format!("Place {k}"))).collect();
        p
    }

    #[test]
    fn onyx_puts_its_field_and_buttons_on_the_frame_under_its_pane() {
        let p = onyx(2, 12);
        let l = layout(&p);
        assert_eq!(l.panel, Rect::new(0, 0, 406, 506));
        assert_eq!(l.pane, Rect::new(9, 9, 250, 458));
        assert_eq!(l.rect(Spot::Program(1)), Some(Rect::new(11, 48, 246, 38)));
        assert_eq!(
            l.rect(Spot::Program(2)),
            Some(Rect::new(11, 94, 246, 38)),
            "8 px for the rule under the pinned rows"
        );
        assert_eq!(
            programs_shown(&p),
            11,
            "nine frequent rows under two pinned"
        );
        assert_eq!(l.rect(Spot::AllPrograms), Some(Rect::new(11, 442, 246, 23)));
        assert_eq!(
            l.rules[..2],
            [Rect::new(20, 90, 232, 1), Rect::new(20, 437, 232, 1)]
        );
        assert_eq!(l.rect(Spot::Search), Some(Rect::new(8, 476, 252, 22)));
        assert_eq!(l.rect(Spot::Shutdown), Some(Rect::new(267, 476, 52, 22)));
        assert_eq!(l.rect(Spot::Lock), Some(Rect::new(319, 476, 53, 22)));
        assert_eq!(
            l.rect(Spot::ShutdownArrow),
            Some(Rect::new(372, 476, 22, 22))
        );
        assert_eq!(l.rect(Spot::Place(0)), Some(Rect::new(267, 44, 132, 33)));
        assert_eq!(l.picture, Some(Rect::new(304, -24, 58, 58)));
        assert_eq!(l.canvas, Rect::new(0, -24, 406, 530));
        assert_eq!(overhang(&p), 24);
    }

    #[test]
    fn onyx_keeps_its_pane_and_places_in_search_mode() {
        let mut p = onyx(1, 3);
        p.key(Key::Char(EditKey::Insert("no".into())));
        p.set_results(vec![ResultGroup {
            title: "Programs".into(),
            rows: vec![row("Notepad")],
        }]);
        let l = layout(&p);
        assert_eq!(l.pane.width, 250);
        assert_eq!(l.headers, [(0, Rect::new(17, 26, 238, 21))]);
        assert_eq!(l.rect(Spot::Result(0, 0)), Some(Rect::new(25, 47, 230, 21)));
        assert!(
            l.rules.iter().any(|r| (r.x, r.width) == (20, 232)),
            "the rule over See more results keeps the pane's width: {:?}",
            l.rules
        );
        assert_eq!(l.rect(Spot::SeeMore).map(|r| r.width), Some(246));
        assert!(l.rect(Spot::Place(3)).is_some(), "the places stay");
        assert!(l.picture.is_some(), "the picture stays");
    }

    #[test]
    fn a_narrow_room_narrows_onyx_by_8_then_its_left_column() {
        let mut p = onyx(1, 3);
        p.room = Some((400, 1000));
        assert_eq!((narrow(&p), shift(&p)), (6, 0));
        p.room = Some((380, 1000));
        let l = layout(&p);
        assert_eq!((narrow(&p), shift(&p)), (8, 18));
        assert_eq!(l.panel.width, 380);
        let arrow = l.rect(Spot::ShutdownArrow).unwrap();
        assert!(
            arrow.right() < l.panel.right(),
            "{arrow:?} stays on the panel"
        );
    }
}
