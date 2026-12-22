//! Flat icon toolbar strip in two sizes: the file dialog's 23 px icon-only strip and Explorer's 30 px strip (24 px icon with a label beside it; one button can latch down).
//! On Explorer's strip, 1 px in, items chain flush: Back 73 px, Forward 46, Up 30, a 6 px separator, Folders 74, a separator, Views 39.
//! Forward is a labelled drop button with an empty label: `Item::DropButton { label: Some(String::new()), .. }` drops [`LABEL_GAP`] but keeps [`LABEL_PAD`].
//! `layout` and `hit` work in the caller's unscaled coordinates; `draw` scales each rect by its `Paint`'s scale.

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{self};
use crate::look::Paint;
use crate::look::widgets::toolbar as look;
use crate::metrics::{ButtonPads, ControlMetrics, ToolbarMetrics};
use crate::raster::{Canvas, Rect};
use crate::style::State;
use crate::text::{Align, TextRenderer};
use crate::theme::{Color, TextUnits};
use accesskit::{NodeId, Role};

pub const BACK: &str = "back";
pub const FORWARD: &str = "forward";
pub const UP: &str = "up";
pub const NEW_FOLDER: &str = "newfolder";
pub const FOLDERS: &str = "folders";
pub const VIEWS: &str = "views";

pub const BUTTON: i32 = widgets::BUTTON_H;

/// Drop arrow width added to a small-strip `DropButton`: 30 px in all.
pub const DROP_W: i32 = 7;

/// Small strip height; a hot button's ring is 22 rows.
pub const HEIGHT: i32 = 22;

/// The contrast to a look's face below which a glass band's ink belongs to another ground.
const GLASS_INK_CONTRAST: f64 = 3.0;

/// Small drop arrow: rows of 5, 3 and 1 px, top row 10 px under the button's top, left edge 9 px in from its right.
const ARROW_DY: i32 = 10;
const ARROW_RIGHT: i32 = 9;

/// Small-strip separator width: a centred 1 px etched line in an 8 px gap.
pub const SEP_W: i32 = 8;

pub use crate::classic::toolbar::BIG_SEP_INSET;

/// Classic's big strip height; a look sets its own in [`ToolbarMetrics::height`].
pub const BIG_HEIGHT: i32 = ToolbarMetrics::CLASSIC.height;

/// The big strip's icon box at 100% text; the art varies within the 24x24 icons, so the box
/// lays out.
pub const BIG_ICON: i32 = 24;

/// The big strip's icon box at text `u`: [`BIG_ICON`] grown as far as the strip's label line
/// grows ([`TextUnits::icon_within`]). Hosts fetch the strip's icons at it.
pub fn big_icon(u: TextUnits) -> i32 {
    let line = ToolbarMetrics::LINE;
    u.icon_within(BIG_ICON, u.len(line) - line)
}

/// [`big_icon`] in a strip `strip_h` px tall whose look stands `h100` px at 100% text: held to
/// the strip's own growth, so `layout` and `draw` agree when a host lays a strip out at 100%
/// and paints it at a grown text size.
fn icon_side(u: TextUnits, strip_h: i32, h100: i32) -> i32 {
    u.icon_within(BIG_ICON, strip_h - h100)
}

/// A big button's left inset, from its frame to its icon box.
pub const BIG_PAD: i32 = 3;

/// Icon box right edge to the label's pen.
pub const LABEL_GAP: i32 = 5;

/// Label advance end to the frame's right edge: 74 - `BIG_PAD` - `BIG_ICON` - `LABEL_GAP` - `measure("Folders")` (35) = 7.
pub const LABEL_PAD: i32 = 7;

/// Drop arrow width on the big strip: Views' 39 px less its 27 px icon part.
pub const BIG_DROP_W: i32 = 12;

/// Big strip separator slot: 6 px, etched line 2 px in.
pub const BIG_SEP_W: i32 = 6;

/// One item in the strip. `id` names it in reports; `label` is drawn right of the icon in big mode and ignored in small mode.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Button {
        id: &'static str,
        icon: Option<Canvas>,
        label: Option<String>,
        enabled: bool,
    },
    DropButton {
        id: &'static str,
        icon: Option<Canvas>,
        label: Option<String>,
        enabled: bool,
    },
    Separator,
}

/// Which half of a `DropButton` the pointer is on: the icon (invokes) or the arrow (drops the menu).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Main,
    Drop,
}

/// The strip's state: items, `hot`, `pressed`, `latched` (held down while its pane is open: Explorer's Folders), and `big` (the 30 px labelled strip).
#[derive(Clone, Debug, PartialEq)]
pub struct ToolBar {
    pub items: Vec<Item>,
    pub hot: Option<usize>,
    pub pressed: Option<usize>,
    pub latched: Option<usize>,
    pub big: bool,
    /// The » button [`fold`] puts at the strip's end: under the pointer, and held while its
    /// menu is open (a host keeping it here hands it to [`draw_fit`] and [`draw_more`]).
    pub more_hot: bool,
    pub more_held: bool,
}

impl ToolBar {
    /// Whether item `i` is an enabled button the keyboard can stop on.
    pub fn live(&self, i: usize) -> bool {
        matches!(
            self.items.get(i),
            Some(Item::Button { enabled: true, .. } | Item::DropButton { enabled: true, .. })
        )
    }

    pub fn first_live(&self) -> Option<usize> {
        (0..self.items.len()).find(|&i| self.live(i))
    }

    /// The next live item past `from`, or before it when `back`, without wrapping.
    pub fn step(&self, from: usize, back: bool) -> Option<usize> {
        match back {
            true => (0..from.min(self.items.len()))
                .rev()
                .find(|&i| self.live(i)),
            false => (from + 1..self.items.len()).find(|&i| self.live(i)),
        }
    }
}

/// The dotted focus box inside a button's `layout` rect `r` (logical px), at `p`'s scale.
pub fn draw_focus(c: &mut Canvas, p: &Paint, r: Rect) {
    let ring = Rect::new(r.x + 3, r.y + 3, r.width - 6, r.height - 6);
    crate::look::widgets::draw_focus_ring(c, p, ring.scaled(p.s), p.cs.button_text);
}

fn label_of(item: &Item) -> Option<&str> {
    match item {
        Item::Button { label, .. } | Item::DropButton { label, .. } => label.as_deref(),
        Item::Separator => None,
    }
}

/// Pads of an unlabelled drop button (Views): no trailing space, its drop part carries one.
const VIEWS_PADS: ButtonPads = ButtonPads {
    inset: BIG_PAD,
    gap: 0,
    trail: 0,
};

/// Arrow offset below the strip's middle for an unlabelled drop button.
const VIEWS_ARROW_DY: i32 = 1;

fn pads(drop: bool, label: Option<&str>, m: &ToolbarMetrics) -> ButtonPads {
    match (drop, label) {
        (true, Some("")) => m.split_empty,
        (true, Some(_)) => m.split,
        (true, None) => VIEWS_PADS,
        (false, Some(_)) => m.labelled,
        (false, None) => m.bare,
    }
}

#[expect(clippy::too_many_arguments)]
fn main_width(
    big: bool,
    drop: bool,
    label: Option<&str>,
    text: &TextRenderer,
    px: u32,
    m: &ToolbarMetrics,
    u: TextUnits,
    icon: i32,
) -> i32 {
    if !big {
        return u.len(BUTTON);
    }
    let pads = pads(drop, label, m);
    let label = match label {
        Some(l) if !l.is_empty() => pads.gap + text.measure(l, false, px),
        _ => 0,
    };
    pads.inset + icon + label + pads.trail
}

fn drop_width(big: bool, item: &Item, m: &ToolbarMetrics, u: TextUnits) -> i32 {
    match (big, is_split(item)) {
        (false, _) => u.len(DROP_W),
        (true, true) => m.split_drop,
        (true, false) => BIG_DROP_W,
    }
}

/// The strip's height: the big one's from the look, the small one's [`HEIGHT`] grown with the
/// text, as its buttons are.
pub fn height(big: bool, cm: &ControlMetrics) -> i32 {
    if big {
        cm.toolbar.height
    } else {
        cm.text.len(HEIGHT)
    }
}

/// Each item's rect inside `r`, flush left to right from the look's lead on the big strip. All share `r.height`.
pub fn layout(
    tb: &ToolBar,
    text: &TextRenderer,
    px: u32,
    r: Rect,
    cm: &ControlMetrics,
) -> Vec<Rect> {
    let (m, u) = (&cm.toolbar, cm.text);
    let line = ToolbarMetrics::LINE;
    let icon = icon_side(u, r.height, m.height - (u.len(line) - line));
    let mut x = r.x + if tb.big { m.lead } else { 0 };
    tb.items
        .iter()
        .map(|item| {
            let w = match item {
                Item::Button { .. } => {
                    main_width(tb.big, false, label_of(item), text, px, m, u, icon)
                }
                Item::DropButton { .. } => {
                    main_width(tb.big, true, label_of(item), text, px, m, u, icon)
                        + drop_width(tb.big, item, m, u)
                }
                Item::Separator => {
                    if tb.big {
                        BIG_SEP_W
                    } else {
                        u.len(SEP_W)
                    }
                }
            };
            let rect = Rect::new(x, r.y, w, r.height);
            x += w;
            rect
        })
        .collect()
}

/// The » button's width, where a strip folds the items it has no room for.
pub const MORE_W: i32 = 14;

/// A strip cut to its room: the rects of the items it shows, and the » button the rest fold
/// into.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fit {
    pub rects: Vec<Rect>,
    pub more: Option<Rect>,
}

impl Fit {
    /// `rects` (from [`layout`], as the host placed them) cut to `r`: those past the last that
    /// fits fold into a » at `r`'s right end, and a separator left last goes with them.
    pub fn new(tb: &ToolBar, mut rects: Vec<Rect>, r: Rect) -> Fit {
        if rects.last().is_none_or(|l| l.right() <= r.right()) {
            return Fit { rects, more: None };
        }
        let more = Rect::new(r.right() - MORE_W, r.y, MORE_W, r.height);
        let mut shown = rects.iter().take_while(|b| b.right() <= more.x).count();
        while shown > 0 && matches!(tb.items.get(shown - 1), Some(Item::Separator)) {
            shown -= 1;
        }
        rects.truncate(shown);
        Fit {
            rects,
            more: Some(more),
        }
    }

    /// The buttons in the » menu, by index, in strip order.
    pub fn folded<'a>(&self, tb: &'a ToolBar) -> impl Iterator<Item = usize> + 'a {
        (self.rects.len()..tb.items.len()).filter(|&i| !matches!(tb.items[i], Item::Separator))
    }

    /// [`hit`] on the items shown, or the ».
    pub fn hit(&self, tb: &ToolBar, x: i32, y: i32) -> Option<Hit> {
        if self.more.is_some_and(|m| m.contains(x, y)) {
            return Some(Hit::More);
        }
        hit(tb, &self.rects, x, y).map(Hit::Item)
    }

    /// The right edge of what the strip shows, the » included; `x` when it shows nothing.
    pub fn right(&self, x: i32) -> i32 {
        (self.more.iter().chain(&self.rects))
            .map(|r| r.right())
            .fold(x, i32::max)
    }
}

/// [`layout`] in `r`, cut to it by [`Fit::new`].
pub fn fit(tb: &ToolBar, text: &TextRenderer, px: u32, r: Rect, cm: &ControlMetrics) -> Fit {
    Fit::new(tb, layout(tb, text, px, r, cm), r)
}

/// The items `f` shows, as [`draw`] or, with `glass_ink`, [`draw_over_glass`] draw them, and its
/// » after them, held while `more_held`.
#[expect(clippy::too_many_arguments)]
pub fn draw_fit(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    tb: &ToolBar,
    r: Rect,
    f: &Fit,
    more_held: bool,
    glass_ink: Option<Color>,
    px: u32,
) {
    draw_strip(c, text, p, tb, r, &f.rects, px, glass_ink);
    if let Some(m) = f.more {
        draw_more(c, p, tb, m, more_held, glass_ink);
    }
}

/// The » button in `r` (logical px), hot as `tb` has it and down while `held`; at rest its glyph
/// takes `glass_ink` over glass.
pub fn draw_more(
    c: &mut Canvas,
    p: &Paint,
    tb: &ToolBar,
    r: Rect,
    held: bool,
    glass_ink: Option<Color>,
) {
    let state = look::state(true, tb.more_hot, held, false);
    let sr = r.scaled(p.s);
    look::draw_button(c, p, sr, None, state);
    let off = look::content_shift(p, state);
    let at = Rect::new(sr.x + off, sr.y + off, sr.width, sr.height);
    let ink = match glass_ink {
        Some(ink) if state == State::Normal => ink,
        _ => look::arrow_ink(p, state),
    };
    crate::taskbar::draw_more(c, at, ink, p.s);
}

/// [`access`] of the items `f` shows, and its » as a button with a menu.
pub fn access_fit(
    tb: &ToolBar,
    r: Rect,
    f: &Fit,
    names: &[String],
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> NodeId {
    let bar = access(tb, r, &f.rects, names, tree, parent, key);
    if let Some(m) = f.more {
        let mut n = access::button(m, &tr!("commandbar-more"), true, false);
        n.set_has_popup(accesskit::HasPopup::Menu);
        tree.push(bar, "more", n);
    }
    bar
}

/// What the pointer is on in a strip [`Fit`] may have folded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Item(usize),
    More,
}

impl Hit {
    pub fn item(self) -> Option<usize> {
        match self {
            Hit::Item(i) => Some(i),
            Hit::More => None,
        }
    }
}

/// The item under `(x, y)`, or `None` over a separator, a disabled item or empty space.
pub fn hit(tb: &ToolBar, rects: &[Rect], x: i32, y: i32) -> Option<usize> {
    hit_part(tb, rects, x, y, &ControlMetrics::CLASSIC).map(|(i, _)| i)
}

/// The item under `(x, y)` and which half: the drop part along its right edge is [`Part::Drop`], the rest [`Part::Main`].
pub fn hit_part(
    tb: &ToolBar,
    rects: &[Rect],
    x: i32,
    y: i32,
    cm: &ControlMetrics,
) -> Option<(usize, Part)> {
    tb.items
        .iter()
        .zip(rects)
        .enumerate()
        .find_map(|(i, (item, rect))| {
            if !rect.contains(x, y) {
                return None;
            }
            match item {
                Item::Button { enabled: true, .. } => Some((i, Part::Main)),
                Item::DropButton { enabled: true, .. } => {
                    let part = if x >= rect.right() - drop_width(tb.big, item, &cm.toolbar, cm.text)
                    {
                        Part::Drop
                    } else {
                        Part::Main
                    };
                    Some((i, part))
                }
                _ => None,
            }
        })
}

/// The icon centred in `r`, shifted `off` (a held button's content moves a pixel), in greys
/// faded by `greyed` (num, den) when disabled.
fn draw_icon(
    c: &mut Canvas,
    r: Rect,
    icon: Option<&Canvas>,
    enabled: bool,
    greyed: (u32, u32),
    off: i32,
) {
    let Some(icon) = icon else {
        return;
    };
    let x = r.x + (r.width - icon.width as i32) / 2 + off;
    let y = r.y + (r.height - icon.height as i32) / 2 + off;
    if enabled {
        c.blit_over(x, y, icon);
    } else {
        c.blit_over_greyed(x, y, icon, greyed.0, greyed.1);
    }
}

/// The big strip's drop arrow, centred in the drop part and `dy` px below the vertical centre.
fn draw_big_arrow(c: &mut Canvas, r: Rect, s: i32, dy: i32, color: crate::theme::Color) {
    let x0 = r.x + (r.width - 5 * s) / 2;
    let y0 = r.y + (r.height - 3 * s) / 2 + dy * s;
    widgets::draw_small_arrow(c, x0, y0, s, color);
}

/// Whether `item` is a split button (a labelled drop button); an unlabelled one keeps its arrow in one frame.
fn is_split(item: &Item) -> bool {
    matches!(item, Item::DropButton { label: Some(_), .. })
}

/// The strip: background over `r`, then each item in its `layout` rect.
pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    tb: &ToolBar,
    r: Rect,
    rects: &[Rect],
    px: u32,
) {
    draw_strip(c, text, p, tb, r, rects, px, None);
}

/// [`draw`] for a strip over its frame's glass, without its separators: the host lays the
/// label glow under the rest, then draws them ([`draw_glass_separators`]). Labels and arrows
/// at rest take `ink`, the glass's own ([`crate::look::ink_on_glass`]), greyed when disabled
/// ([`crate::look::greyed_on_glass`]).
#[expect(clippy::too_many_arguments)]
pub fn draw_over_glass(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    tb: &ToolBar,
    r: Rect,
    rects: &[Rect],
    ink: Color,
    px: u32,
) {
    draw_strip(c, text, p, tb, r, rects, px, Some(ink));
}

/// The separators of a strip over its frame's glass, each in its `layout` rect.
pub fn draw_glass_separators(c: &mut Canvas, p: &Paint, tb: &ToolBar, rects: &[Rect]) {
    for (item, &rect) in tb.items.iter().zip(rects) {
        if matches!(item, Item::Separator) {
            look::draw_glass_separator(c, p, tb.big, rect.scaled(p.s));
        }
    }
}

#[expect(clippy::too_many_arguments)]
fn draw_strip(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    tb: &ToolBar,
    r: Rect,
    rects: &[Rect],
    px: u32,
    glass_ink: Option<Color>,
) {
    let (s, u) = (p.s, p.text);
    let m = &p.look.controls_at_100().toolbar;
    let icon_px = icon_side(u, r.height, m.height);
    look::draw_background(c, p, r.scaled(s));
    for (i, (item, &rect)) in tb.items.iter().zip(rects).enumerate() {
        let sr = rect.scaled(s);
        let (Item::Button {
            icon,
            label,
            enabled,
            ..
        }
        | Item::DropButton {
            icon,
            label,
            enabled,
            ..
        }) = item
        else {
            if glass_ink.is_none() {
                look::draw_separator(c, p, tb.big, sr);
            }
            continue;
        };
        let (icon, label, enabled) = (icon.as_ref(), label.as_deref(), *enabled);
        let drop = matches!(item, Item::DropButton { .. });
        let state = look::state(
            enabled,
            tb.hot == Some(i),
            tb.pressed == Some(i),
            tb.latched == Some(i),
        );
        let drop_w = drop_width(tb.big, item, m, u) * s;
        let split = is_split(item).then(|| sr.right() - drop_w);
        look::draw_button(c, p, sr, split, state);
        let off = look::content_shift(p, state);

        let main_w = main_width(tb.big, drop, label, text, px, m, u, icon_px) * s;
        let pads = pads(drop, label, m);
        let icon_box = if tb.big {
            let px = icon_px * s;
            Rect::new(sr.x + pads.inset * s, sr.y + (sr.height - px) / 2, px, px)
        } else {
            Rect::new(sr.x, sr.y, main_w, sr.height)
        };
        let greyed = match glass_ink {
            Some(_) => crate::look::GREYED_ICON_ON_GLASS,
            None => (1, 2),
        };
        // Glass is as dark as the look's faces, but for a band whose ink would not read on them.
        let (face, ink) = (p.cs.button_face, glass_ink.unwrap_or(p.cs.button_text));
        let ground = match glass_ink {
            Some(ink) if ink.contrast(face) < GLASS_INK_CONTRAST => ink.inverted(),
            _ => face,
        };
        let grounded = icon.map(|i| crate::icon::on_ground(i, ground, ink, s));
        draw_icon(c, icon_box, grounded.as_deref(), enabled, greyed, off);

        if tb.big
            && let Some(label) = label
        {
            let lx = icon_box.right() + pads.gap * s + off;
            let lr = Rect::new(lx, sr.y + off, sr.right() - lx, sr.height);
            match glass_ink {
                Some(ink) if state == State::Normal => {
                    text.draw(c, lr, label, false, ink, Align::Left, px);
                }
                Some(ink) if state == State::Disabled => {
                    let ink = crate::look::greyed_on_glass(p, ink);
                    text.draw(c, lr, label, false, ink, Align::Left, px);
                }
                _ => look::draw_label(c, text, p, lr, label, state, px),
            }
        }

        if drop {
            let arrow_r = Rect::new(sr.right() - drop_w + off, sr.y + off, drop_w, sr.height);
            let color = match glass_ink {
                Some(ink) if state == State::Normal => ink,
                Some(ink) if state == State::Disabled => crate::look::greyed_on_glass(p, ink),
                _ => look::arrow_ink(p, state),
            };
            if tb.big {
                let dy = if split.is_some() {
                    m.split_arrow_dy
                } else {
                    VIEWS_ARROW_DY
                };
                draw_big_arrow(c, arrow_r, s, dy, color);
            } else {
                // The 5x3 arrow keeps its px; its centre moves with the grown button.
                let x0 = sr.right() - (u.len(2 * ARROW_RIGHT - 5) + 5) / 2 * s + off;
                let y0 = sr.y + (u.len(2 * ARROW_DY + 3) - 3) / 2 * s + off;
                widgets::draw_small_arrow(c, x0, y0, s, color);
            }
        }
    }
}

fn spoken_name(id: &str) -> String {
    match id {
        BACK => tr!("toolbar-back"),
        FORWARD => tr!("toolbar-forward"),
        UP => tr!("toolbar-up"),
        FOLDERS => tr!("toolbar-folders"),
        VIEWS => tr!("toolbar-views"),
        "newfolder" => tr!("toolbar-create-new-folder"),
        other => other.to_string(),
    }
}

/// Item `i`'s name, its accessible name and tip: its label, else `names[i]` when the host gives
/// one, else what its id stands for; `None` for a separator.
pub fn name(tb: &ToolBar, i: usize, names: &[String]) -> Option<String> {
    let (Item::Button { id, label, .. } | Item::DropButton { id, label, .. }) = tb.items.get(i)?
    else {
        return None;
    };
    let label =
        (label.as_deref().filter(|l| !l.is_empty())).or_else(|| names.get(i).map(String::as_str));
    Some(label.map_or_else(|| spoken_name(id), str::to_string))
}

/// The toolbar's `access` part over `rects` (from [`layout`]); an icon-only button is named
/// `names[i]` when the host gives one, else by what its id stands for.
pub fn access(
    tb: &ToolBar,
    r: Rect,
    rects: &[Rect],
    names: &[String],
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> NodeId {
    let bar = tree.push(parent, key, access::node(Role::Toolbar, r));
    for (i, (item, rect)) in tb.items.iter().zip(rects).enumerate() {
        let (id, enabled, drop) = match item {
            Item::Button { id, enabled, .. } => (*id, *enabled, false),
            Item::DropButton { id, enabled, .. } => (*id, *enabled, true),
            Item::Separator => continue,
        };
        let label = name(tb, i, names).unwrap_or_default();
        let mut n = access::button(*rect, &label, enabled, false);
        if drop {
            n.set_has_popup(accesskit::HasPopup::Menu);
        }
        if tb.latched == Some(i) {
            n.set_toggled(accesskit::Toggled::True);
        }
        tree.push(bar, id, n);
    }
    bar
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;
    use crate::theme::{FontConfig, Theme};

    const FOLDERS_W: i32 = 74;
    const VIEWS_W: i32 = 39;
    const FORWARD_W: i32 = 46;

    fn renderer() -> TextRenderer {
        TextRenderer::load(&FontConfig::default())
    }

    fn button(id: &'static str, label: Option<&str>, enabled: bool) -> Item {
        Item::Button {
            id,
            icon: None,
            label: label.map(str::to_string),
            enabled,
        }
    }

    fn drop_button(id: &'static str, label: Option<&str>, enabled: bool) -> Item {
        Item::DropButton {
            id,
            icon: None,
            label: label.map(str::to_string),
            enabled,
        }
    }

    fn small(items: Vec<Item>) -> ToolBar {
        ToolBar {
            items,
            hot: None,
            pressed: None,
            latched: None,
            big: false,
            more_hot: false,
            more_held: false,
        }
    }

    fn explorer_strip() -> ToolBar {
        ToolBar {
            items: vec![
                drop_button(BACK, Some("Back"), true),
                drop_button(FORWARD, Some(""), false),
                button(UP, None, true),
                Item::Separator,
                button(FOLDERS, Some("Folders"), true),
                Item::Separator,
                drop_button(VIEWS, None, true),
            ],
            hot: None,
            pressed: None,
            latched: Some(4),
            big: true,
            more_hot: false,
            more_held: false,
        }
    }

    #[test]
    fn a_name_is_the_label_else_the_hosts_else_the_id() {
        let tb = explorer_strip();
        let tips: Vec<Option<String>> = (0..tb.items.len()).map(|i| name(&tb, i, &[])).collect();
        let want = ["Back", "Forward", "Up", "", "Folders", "", "Views"];
        let want: Vec<Option<String>> = (want.iter())
            .map(|w| (!w.is_empty()).then(|| w.to_string()))
            .collect();
        assert_eq!(tips, want);
        let names = vec![String::new(), String::new(), "Parent folder".to_string()];
        assert_eq!(name(&tb, 2, &names).as_deref(), Some("Parent folder"));
        assert_eq!(name(&tb, 0, &names).as_deref(), Some("Back"));
    }

    #[test]
    fn layout_places_the_four_buttons_on_the_small_grid() {
        const EXPECTED_BUTTON: i32 = 23;
        const EXPECTED_DROP: i32 = 7;
        let text = renderer();
        let tb = small(vec![
            drop_button(BACK, None, false),
            button(UP, None, true),
            button(NEW_FOLDER, None, true),
            drop_button(VIEWS, None, true),
        ]);
        let r = Rect::new(0, 0, 200, HEIGHT);
        let rects = layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC);
        assert_eq!(rects.len(), 4);
        assert_eq!(rects[0].width, EXPECTED_BUTTON + EXPECTED_DROP);
        assert_eq!(rects[1].width, EXPECTED_BUTTON);
        assert_eq!(rects[1].height, HEIGHT);
        assert_eq!(rects[1].x, rects[0].right());
    }

    /// At 200% text the small strip doubles: 46 px buttons, a 14 px drop part and a 44 px
    /// strip, a 32 px icon centred in its button and the drop arrow's middle 13 px in from the
    /// right.
    #[test]
    fn at_200_percent_the_small_strip_doubles() {
        use crate::theme::Color;
        const RED: Color = Color::rgb(255, 0, 0);
        let u = TextUnits::new(22, 11);
        let cm = ControlMetrics::CLASSIC.grown(u);
        let text = renderer();
        let mut icon = Canvas::new(32, 32);
        icon.fill_rect(icon.bounds(), RED);
        let tb = small(vec![
            Item::Button {
                id: UP,
                icon: Some(icon),
                label: None,
                enabled: true,
            },
            Item::Separator,
            drop_button(VIEWS, None, true),
        ]);
        let h = height(false, &cm);
        assert_eq!(h, 44);
        let rects = layout(&tb, &text, 22, Rect::new(0, 0, 200, h), &cm);
        let widths: Vec<i32> = rects.iter().map(|r| r.width).collect();
        assert_eq!(widths, [46, 16, 60]);
        assert!(rects.iter().all(|r| r.height == 44));
        let cs = Theme::default().colors;
        let p = Paint {
            text: u,
            ..classic_paint(&cs, 1)
        };
        let mut c = Canvas::new(200, 44);
        draw(&mut c, &text, &p, &tb, Rect::new(0, 0, 200, 44), &rects, 22);
        let red: Vec<(i32, i32)> = (0..44)
            .flat_map(|y| (0..46).map(move |x| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == RED.argb())
            .collect();
        assert_eq!(red.first(), Some(&(7, 6)), "the icon's top-left");
        assert_eq!(red.last(), Some(&(38, 37)), "the icon's bottom-right");
        let views = rects[2];
        let arrow: Vec<i32> = (views.x..views.right())
            .filter(|&x| c.get(x, 21) == cs.button_text.argb())
            .collect();
        assert_eq!(
            arrow,
            (views.right() - 15..views.right() - 10).collect::<Vec<_>>(),
            "the arrow's top row"
        );
    }

    #[test]
    fn a_small_button_ignores_its_label() {
        let text = renderer();
        let plain = small(vec![button(UP, None, true)]);
        let labelled = small(vec![button(UP, Some("Up One Level"), true)]);
        let r = Rect::new(0, 0, 200, HEIGHT);
        assert_eq!(
            layout(&plain, &text, 11, r, &ControlMetrics::CLASSIC)[0].width,
            layout(&labelled, &text, 11, r, &ControlMetrics::CLASSIC)[0].width
        );
    }

    #[test]
    fn big_layout_places_explorers_strip() {
        crate::pins::fonts();
        let text = renderer();
        let tb = explorer_strip();
        let r = Rect::new(0, 27, 400, BIG_HEIGHT);
        let rects = layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC);
        let edges: Vec<(i32, i32)> = rects.iter().map(|b| (b.x, b.width)).collect();
        assert_eq!(
            edges,
            vec![
                (1, 73),          // Back, labelled drop button
                (74, FORWARD_W),  // Forward, empty label
                (120, 30),        // Up
                (150, BIG_SEP_W), // separator, line at 152/153
                (156, FOLDERS_W), // Folders, x 156..229
                (230, BIG_SEP_W), // separator, line at 232/233
                (236, VIEWS_W),   // Views, x 236..274
            ]
        );
        assert!(rects.iter().all(|b| b.height == BIG_HEIGHT));
    }

    #[test]
    fn blues_big_strip_lays_out_wider_history_buttons() {
        crate::pins::fonts();
        let text = renderer();
        let tb = explorer_strip();
        let cm = crate::interfaces::blue_theme(crate::blue::Variant::Blue)
            .look
            .controls_at_100();
        let r = Rect::new(0, 24, 792, 38);
        let rects = layout(&tb, &text, 11, r, &cm);
        let edges: Vec<(i32, i32)> = rects.iter().map(|b| (b.x, b.width)).collect();
        assert_eq!(
            edges,
            vec![
                (2, 77),
                (79, 51),
                (130, 32),
                (162, BIG_SEP_W),
                (168, FOLDERS_W),
                (242, BIG_SEP_W),
                (248, VIEWS_W),
            ]
        );
        assert_eq!(
            drop_width(true, &tb.items[0], &cm.toolbar, TextUnits::ONE),
            14
        );
        assert_eq!(
            drop_width(true, &tb.items[6], &cm.toolbar, TextUnits::ONE),
            BIG_DROP_W
        );
        let back = pads(true, Some("Back"), &cm.toolbar);
        assert_eq!((back.inset, back.gap), (6, 5));
        let folders = pads(false, Some("Folders"), &cm.toolbar);
        assert_eq!((folders.inset, folders.gap), (3, 4));
        let b = rects[0];
        assert_eq!(
            hit_part(&tb, &rects, b.right() - 14, 30, &cm),
            Some((0, Part::Drop))
        );
        assert_eq!(
            hit_part(&tb, &rects, b.right() - 15, 30, &cm),
            Some((0, Part::Main))
        );
    }

    #[test]
    fn an_empty_label_reserves_its_trailing_pad() {
        let text = renderer();
        let r = Rect::new(0, 0, 400, BIG_HEIGHT);
        let width = |label: Option<&str>| {
            let tb = ToolBar {
                items: vec![drop_button(FORWARD, label, true)],
                hot: None,
                pressed: None,
                latched: None,
                big: true,
                more_hot: false,
                more_held: false,
            };
            layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC)[0].width
        };
        assert_eq!(width(Some("")), FORWARD_W, "Forward 74..119");
        assert_eq!(width(Some("")), BIG_PAD + BIG_ICON + LABEL_PAD + BIG_DROP_W);
        assert_eq!(width(None), VIEWS_W, "Views 308..346");
    }

    #[test]
    fn a_big_labelled_button_places_its_icon_and_label() {
        crate::pins::fonts();
        const FRAME: i32 = 228;
        const ICON_BOX: i32 = 231;
        const LABEL_PEN: i32 = 260;
        assert_eq!(FRAME + BIG_PAD, ICON_BOX);
        assert_eq!(ICON_BOX + BIG_ICON + LABEL_GAP, LABEL_PEN);
        let text = renderer();
        assert_eq!(
            BIG_PAD + BIG_ICON + LABEL_GAP + text.measure("Folders", false, 11) + LABEL_PAD,
            FOLDERS_W
        );
    }

    #[test]
    fn a_big_drop_arrow_inks_at_338() {
        const FRAME: i32 = 308;
        const ARROW_X: i32 = 338;
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = renderer();
        let tb = ToolBar {
            items: vec![drop_button(VIEWS, None, true)],
            hot: None,
            pressed: None,
            latched: None,
            big: true,
            more_hot: false,
            more_held: false,
        };
        let r = Rect::new(FRAME, 0, VIEWS_W, BIG_HEIGHT);
        let mut c = Canvas::new((FRAME + 60) as u32, BIG_HEIGHT as u32);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(&mut c, &text, &classic_paint(cs, 1), &tb, r, &[r], 11);
        let inked: Vec<i32> = (FRAME..FRAME + VIEWS_W)
            .filter(|&x| (0..BIG_HEIGHT).any(|y| c.get(x, y) == cs.button_text.argb()))
            .collect();
        assert_eq!(inked.first().copied(), Some(ARROW_X));
        assert_eq!(inked.len(), 5, "the arrow is 5 px at its widest row");
    }

    /// The big strip grows with its labels' line, 13 px at 100%, and its icons grow as far,
    /// centred down it 3 px from either edge. The small strip grows with the text.
    #[test]
    fn a_big_strip_grows_to_fit_its_grown_labels_and_icons() {
        const EXPECTED: [(u32, i32, i32); 3] = [(100, 30, 24), (150, 37, 31), (200, 43, 37)];
        for (pct, h, side) in EXPECTED {
            let theme = Theme::default().with_text_size(pct);
            let cm = theme.controls();
            assert_eq!(height(true, &cm), h, "{pct}%");
            assert_eq!(
                height(false, &cm),
                theme.text.len(HEIGHT),
                "{pct}%: the small strip grows with the text"
            );
            let text = TextRenderer::load(&theme.fonts);
            let px = theme.fonts.size_px;
            assert_eq!(big_icon(theme.text), side, "{pct}%");
            let mut icon = Canvas::new(side as u32, side as u32);
            let red = crate::theme::Color::rgb(255, 0, 0);
            icon.fill_rect(icon.bounds(), red);
            let tb = ToolBar {
                items: vec![Item::Button {
                    id: FOLDERS,
                    icon: Some(icon),
                    label: Some("Folders".into()),
                    enabled: true,
                }],
                ..explorer_strip()
            };
            let r = Rect::new(0, 0, 200, h);
            let rects = layout(&tb, &text, px, r, &cm);
            assert_eq!(rects[0].height, h);
            let mut c = Canvas::new(200, h as u32);
            draw(&mut c, &text, &theme.paint(), &tb, r, &rects, px);
            let top = (h - side) / 2;
            assert_eq!(top, 3, "{pct}%");
            let x = rects[0].x + BIG_PAD + 1;
            assert_eq!(c.get(x, top), red.argb(), "{pct}%");
            assert_eq!(c.get(x, top + side - 1), red.argb(), "{pct}%");
            assert_ne!(c.get(x, top - 1), red.argb(), "{pct}%");
            assert_ne!(c.get(x, top + side), red.argb(), "{pct}%");
            let ink = theme.colors.button_text.argb();
            let rows: Vec<i32> = (0..h)
                .filter(|&y| (x + side..200).any(|x| c.get(x, y) == ink))
                .collect();
            let (first, last) = (rows[0], *rows.last().unwrap());
            assert!(
                first > 1 && last < h - 2,
                "{pct}%: the label's ink {first}..={last} sits inside the strip"
            );
        }
    }

    #[test]
    fn hit_finds_the_item_under_the_pointer() {
        let text = renderer();
        let tb = small(vec![
            button(UP, None, true),
            Item::Separator,
            button(NEW_FOLDER, None, true),
        ]);
        let r = Rect::new(0, 0, 200, HEIGHT);
        let rects = layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC);
        assert_eq!(hit(&tb, &rects, rects[0].x + 2, r.y + 2), Some(0));
        assert_eq!(
            hit(&tb, &rects, rects[1].x + 1, r.y + 2),
            None,
            "a separator is not hittable"
        );
        assert_eq!(hit(&tb, &rects, r.x + 199, r.y + 2), None);
    }

    #[test]
    fn hit_part_splits_a_drop_button() {
        let text = renderer();
        let tb = ToolBar {
            items: vec![drop_button(VIEWS, None, true), button(UP, None, true)],
            hot: None,
            pressed: None,
            latched: None,
            big: true,
            more_hot: false,
            more_held: false,
        };
        let r = Rect::new(0, 0, 200, BIG_HEIGHT);
        let rects = layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC);
        let b = rects[0];
        assert_eq!(
            hit_part(&tb, &rects, b.x + 2, 4, &ControlMetrics::CLASSIC),
            Some((0, Part::Main))
        );
        assert_eq!(
            hit_part(
                &tb,
                &rects,
                b.right() - BIG_DROP_W,
                4,
                &ControlMetrics::CLASSIC
            ),
            Some((0, Part::Drop))
        );
        assert_eq!(
            hit_part(
                &tb,
                &rects,
                b.right() - BIG_DROP_W - 1,
                4,
                &ControlMetrics::CLASSIC
            ),
            Some((0, Part::Main))
        );
        assert_eq!(
            hit_part(&tb, &rects, rects[1].x + 2, 4, &ControlMetrics::CLASSIC),
            Some((1, Part::Main))
        );
    }

    #[test]
    fn a_strip_too_narrow_folds_from_the_first_button_past_the_room_into_more() {
        let text = renderer();
        let tb = small(vec![
            button(UP, None, true),
            Item::Separator,
            button(NEW_FOLDER, None, true),
            button(FOLDERS, None, true),
        ]);
        let cm = ControlMetrics::CLASSIC;
        let wide = Rect::new(0, 0, 400, HEIGHT);
        let rects = layout(&tb, &text, 11, wide, &cm);
        let all = Fit::new(&tb, rects.clone(), wide);
        assert_eq!((all.rects.len(), all.more), (4, None), "everything fits");
        let narrow = Rect::new(0, 0, rects[2].right() + MORE_W - 1, HEIGHT);
        let f = Fit::new(&tb, rects.clone(), narrow);
        assert_eq!(f.rects, rects[..1], "the separator left last folds too");
        let m = Rect::new(narrow.right() - MORE_W, 0, MORE_W, HEIGHT);
        assert_eq!(f.more, Some(m));
        assert_eq!(f.right(0), narrow.right(), "the » ends the strip");
        assert_eq!(f.folded(&tb).collect::<Vec<_>>(), [2, 3]);
        assert_eq!(f.hit(&tb, m.x + 2, 4), Some(Hit::More));
        assert_eq!(f.hit(&tb, rects[0].x + 2, 4), Some(Hit::Item(0)));
        assert_eq!(
            f.hit(&tb, rects[2].x + 2, 4),
            None,
            "a folded button is not hit"
        );
    }

    #[test]
    fn the_more_button_is_pinned_at_rest_hot_and_held_per_interface_and_scale() {
        crate::pins::fonts();
        let r = Rect::new(0, 0, MORE_W, HEIGHT);
        let mut got = Vec::new();
        for i in [
            crate::interface::Interface::Classic,
            crate::interface::Interface::Blue,
        ] {
            let theme = crate::interfaces::theme_for(i);
            for s in [1, 2] {
                let p = Paint { s, ..theme.paint() };
                for (name, hot, held) in [
                    ("rest", false, false),
                    ("hot", true, false),
                    ("held", true, true),
                ] {
                    let tb = ToolBar {
                        more_hot: hot,
                        more_held: held,
                        ..small(Vec::new())
                    };
                    let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                    c.fill_rect(c.bounds(), p.cs.button_face);
                    draw_more(&mut c, &p, &tb, r, held, None);
                    got.push((format!("{i:?}@{s} {name}"), crate::pins::fnv(&c)));
                }
            }
        }
        let distinct: std::collections::HashSet<_> = got.iter().map(|g| g.1).collect();
        assert_eq!(distinct.len(), got.len(), "each state draws apart");
        crate::pins::check("toolbar_more", &got);
    }

    #[test]
    fn a_folded_labelled_strip_is_pinned_per_interface_scale_and_more_state() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for i in [
            crate::interface::Interface::Classic,
            crate::interface::Interface::Blue,
        ] {
            let theme = crate::interfaces::theme_for(i);
            let (text, px) = (TextRenderer::load(&theme.fonts), theme.fonts.size_px);
            let cm = theme.look.controls_at_100();
            let r = Rect::new(0, 0, 150, height(true, &cm));
            for s in [1, 2] {
                let p = Paint { s, ..theme.paint() };
                for (name, hot, held) in [
                    ("rest", false, false),
                    ("hot", true, false),
                    ("held", true, true),
                ] {
                    let tb = ToolBar {
                        more_hot: hot,
                        more_held: held,
                        ..explorer_strip()
                    };
                    let f = fit(&tb, &text, px, r, &cm);
                    let more = f.more.expect("Folders and Views fold");
                    assert!(f.rects.len() >= 2, "{i:?}: Back and Forward show");
                    assert!(f.rects.last().unwrap().right() <= more.x, "{i:?}: » last");
                    let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                    draw_fit(&mut c, &text, &p, &tb, r, &f, tb.more_held, None, px);
                    got.push((format!("{i:?}@{s} {name}"), crate::pins::fnv(&c)));
                }
            }
        }
        let distinct: std::collections::HashSet<_> = got.iter().map(|g| g.1).collect();
        assert_eq!(distinct.len(), got.len(), "each state draws apart");
        crate::pins::check("toolbar_folded", &got);
    }

    #[test]
    fn over_glass_the_more_glyph_at_rest_takes_the_glass_ink() {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
        let ink = crate::look::ink_on_glass(&theme).expect("Glass inks over glass");
        let r = Rect::new(0, 0, MORE_W, BIG_HEIGHT);
        let tb = small(Vec::new());
        let mut c = Canvas::new(MORE_W as u32, BIG_HEIGHT as u32);
        draw_more(&mut c, &theme.paint(), &tb, r, false, Some(ink));
        let opaque = |p: &&u32| *p >> 24 == 0xFF;
        let want = 0xFF00_0000 | u32::from(ink.r) << 16 | u32::from(ink.g) << 8 | u32::from(ink.b);
        assert!(
            c.pixels.iter().filter(opaque).all(|&p| p == want),
            "the glyph's solid pixels are the glass ink"
        );
        assert!(c.pixels.contains(&want), "the glyph draws");
    }

    #[test]
    fn over_glass_a_dark_line_icon_takes_a_light_glass_ink_and_keeps_its_own_beside_a_dark_one() {
        use crate::glass::{Mode, Settings, Style};
        use crate::icon::testing::{GLYPH_GREY, dark_glyph};
        let onyx = Settings {
            style: Style::Onyx,
            opaque_when_maximized: true,
            ..Default::default()
        };
        let dark = Settings {
            mode: Mode::Dark,
            ..Default::default()
        };
        // Light Onyx fills a maximized window's band with dark navy.
        for (what, settings, maximized, light_ink) in [
            ("light Glass", Settings::default(), false, false),
            ("dark Glass", dark, false, true),
            ("light Onyx", onyx, false, false),
            ("light Onyx, maximized", onyx, true, true),
        ] {
            for active in [true, false] {
                let glass = crate::interface::Interface::Glass;
                let mut theme =
                    crate::interfaces::theme_with(glass, Default::default(), false, &settings);
                (theme.maximized, theme.active) = (maximized, active);
                let ink = crate::look::ink_on_glass(&theme).unwrap();
                let (text, px) = (renderer(), theme.fonts.size_px);
                let tb = small(vec![Item::Button {
                    id: "find",
                    icon: Some(dark_glyph(16, 1)),
                    label: None,
                    enabled: true,
                }]);
                let r = Rect::new(0, 0, 100, HEIGHT);
                let f = fit(&tb, &text, px, r, &theme.look.controls_at_100());
                let mut c = Canvas::new(r.width as u32, r.height as u32);
                let p = theme.paint();
                draw_fit(&mut c, &text, &p, &tb, r, &f, false, Some(ink), px);
                let b = f.rects[0];
                let want = if light_ink { ink } else { GLYPH_GREY };
                let got = c.get(b.x + b.width / 2, b.y + b.height / 2);
                assert_eq!(got, want.argb(), "{what}, active {active}");
            }
        }
    }

    #[test]
    fn a_disabled_button_is_not_hittable() {
        let text = renderer();
        let tb = small(vec![drop_button(BACK, None, false)]);
        let r = Rect::new(0, 0, 200, HEIGHT);
        let rects = layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC);
        assert_eq!(hit(&tb, &rects, rects[0].x + 2, r.y + 2), None);
    }

    #[test]
    fn the_focus_box_sits_3_px_inside_the_button_at_scale_1_and_2() {
        crate::pins::fonts();
        let cs = Theme::default().colors;
        let r = Rect::new(0, 0, 23, HEIGHT);
        let mut got = Vec::new();
        for s in [1, 2] {
            let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
            c.fill_rect(c.bounds(), cs.button_face);
            draw_focus(&mut c, &classic_paint(&cs, s), r);
            let inked: Vec<(i32, i32)> = (0..r.height * s)
                .flat_map(|y| (0..r.width * s).map(move |x| (x, y)))
                .filter(|&(x, y)| c.get(x, y) != cs.button_face.argb())
                .collect();
            let left = inked.iter().map(|p| p.0).min();
            let top = inked.iter().map(|p| p.1).min();
            assert_eq!((left, top), (Some(3 * s), Some(3 * s)), "@{s}");
            got.push((format!("@{s}"), crate::pins::fnv(&c)));
        }
        crate::pins::check("toolbar_focus", &got);
    }

    #[test]
    fn a_hot_button_gets_the_thin_raised_border() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = renderer();
        let tb = ToolBar {
            hot: Some(0),
            ..small(vec![button(UP, None, true)])
        };
        let r = Rect::new(0, 0, 40, HEIGHT);
        let mut c = Canvas::new(40, HEIGHT as u32);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &tb,
            r,
            &layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC),
            11,
        );
        let rects = layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC);
        let b = rects[0];
        assert_eq!(c.get(b.x, b.y), cs.button_hilight.argb());
        assert_eq!(
            c.get(b.right() - 1, b.bottom() - 1),
            cs.button_shadow.argb()
        );

        let cold = ToolBar { hot: None, ..tb };
        let mut c2 = Canvas::new(40, HEIGHT as u32);
        c2.fill_rect(c2.bounds(), cs.button_face);
        draw(
            &mut c2,
            &text,
            &classic_paint(cs, 1),
            &cold,
            r,
            &layout(&cold, &text, 11, r, &ControlMetrics::CLASSIC),
            11,
        );
        assert_eq!(c2.get(b.x, b.y), cs.button_face.argb());
    }

    #[test]
    fn a_pressed_button_gets_the_inverted_bevel() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = renderer();
        let tb = ToolBar {
            pressed: Some(0),
            ..small(vec![button(UP, None, true)])
        };
        let r = Rect::new(0, 0, 40, HEIGHT);
        let mut c = Canvas::new(40, HEIGHT as u32);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &tb,
            r,
            &layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC),
            11,
        );
        let b = layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC)[0];
        assert_eq!(c.get(b.x, b.y), cs.button_shadow.argb());
        assert_eq!(
            c.get(b.right() - 1, b.bottom() - 1),
            cs.button_hilight.argb()
        );
    }

    #[test]
    fn a_latched_button_sinks_over_a_plain_face_even_when_hot() {
        crate::pins::fonts();
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = renderer();
        let tb = ToolBar {
            items: vec![button(FOLDERS, Some("Folders"), true)],
            hot: Some(0),
            pressed: None,
            latched: Some(0),
            big: true,
            more_hot: false,
            more_held: false,
        };
        let r = Rect::new(0, 0, FOLDERS_W, BIG_HEIGHT);
        let mut c = Canvas::new(FOLDERS_W as u32, BIG_HEIGHT as u32);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(&mut c, &text, &classic_paint(cs, 1), &tb, r, &[r], 11);
        assert_eq!(c.get(0, 5), cs.button_shadow.argb(), "left edge");
        assert_eq!(
            c.get(FOLDERS_W - 1, 5),
            cs.button_hilight.argb(),
            "right edge"
        );
        for (x, y) in [(22, 5), (23, 5), (22, 6)] {
            assert_eq!(c.get(x, y), cs.button_face.argb(), "no dither at {x},{y}");
        }
    }

    #[test]
    fn a_big_button_gets_the_hot_border_and_the_pressed_shift() {
        crate::pins::fonts();
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = renderer();
        let render = |hot: Option<usize>, pressed: Option<usize>| {
            let tb = ToolBar {
                items: vec![button(FOLDERS, Some("Folders"), true)],
                hot,
                pressed,
                latched: None,
                big: true,
                more_hot: false,
                more_held: false,
            };
            let r = Rect::new(0, 0, FOLDERS_W, BIG_HEIGHT);
            let mut c = Canvas::new(FOLDERS_W as u32, BIG_HEIGHT as u32);
            c.fill_rect(c.bounds(), cs.button_face);
            draw(&mut c, &text, &classic_paint(cs, 1), &tb, r, &[r], 11);
            c
        };
        let label_pen = |c: &Canvas| {
            (0..FOLDERS_W)
                .find(|&x| (0..BIG_HEIGHT).any(|y| c.get(x, y) == cs.button_text.argb()))
                .expect("the label inks something")
        };

        let hot = render(Some(0), None);
        assert_eq!(hot.get(0, 0), cs.button_hilight.argb());
        assert_eq!(
            hot.get(FOLDERS_W - 1, BIG_HEIGHT - 1),
            cs.button_shadow.argb()
        );
        assert_eq!(label_pen(&hot), BIG_PAD + BIG_ICON + LABEL_GAP);

        let pressed = render(None, Some(0));
        assert_eq!(pressed.get(0, 0), cs.button_shadow.argb());
        assert_eq!(
            pressed.get(FOLDERS_W - 1, BIG_HEIGHT - 1),
            cs.button_hilight.argb()
        );
        assert_eq!(
            label_pen(&pressed),
            BIG_PAD + BIG_ICON + LABEL_GAP + 1,
            "held content shifts one px right"
        );
    }

    #[test]
    fn a_big_separator_etches_its_inset_line() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = renderer();
        let tb = ToolBar {
            items: vec![Item::Separator],
            hot: None,
            pressed: None,
            latched: None,
            big: true,
            more_hot: false,
            more_held: false,
        };
        let r = Rect::new(0, 0, BIG_SEP_W, BIG_HEIGHT);
        let mut c = Canvas::new(BIG_SEP_W as u32, BIG_HEIGHT as u32);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(&mut c, &text, &classic_paint(cs, 1), &tb, r, &[r], 11);
        for y in BIG_SEP_INSET..BIG_HEIGHT - BIG_SEP_INSET {
            assert_eq!(c.get(BIG_SEP_INSET, y), cs.button_shadow.argb(), "y {y}");
            assert_eq!(
                c.get(BIG_SEP_INSET + 1, y),
                cs.button_hilight.argb(),
                "y {y}"
            );
        }
        assert_eq!(c.get(BIG_SEP_INSET, 0), cs.button_face.argb());
        assert_eq!(c.get(BIG_SEP_INSET, BIG_HEIGHT - 1), cs.button_face.argb());
        assert_eq!(c.get(0, BIG_HEIGHT / 2), cs.button_face.argb());
    }

    #[test]
    fn over_glass_a_separator_waits_for_the_host_and_draws_two_faint_lines() {
        use crate::interface::Interface;
        let text = renderer();
        let tb = ToolBar {
            items: vec![Item::Separator],
            hot: None,
            pressed: None,
            latched: None,
            big: true,
            more_hot: false,
            more_held: false,
        };
        let r = Rect::new(0, 0, BIG_SEP_W, BIG_HEIGHT);
        for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
            let theme = crate::interfaces::theme_with(
                Interface::Glass,
                Default::default(),
                false,
                &crate::glass::Settings {
                    mode,
                    ..Default::default()
                },
            );
            let p = theme.paint();
            let mut c = Canvas::new(BIG_SEP_W as u32, BIG_HEIGHT as u32);
            let white = Color::rgb(0xFF, 0xFF, 0xFF);
            draw_over_glass(&mut c, &text, &p, &tb, r, &[r], white, 11);
            assert!(c.pixels.iter().all(|&px| px == 0), "{mode:?}: nothing yet");
            draw_glass_separators(&mut c, &p, &tb, &[r]);
            let y = BIG_HEIGHT / 2;
            let alphas: Vec<u32> = (0..BIG_SEP_W).map(|x| c.get(x, y) >> 24).collect();
            assert_eq!(
                alphas.iter().filter(|&&a| a != 0).count(),
                2,
                "{mode:?}: two lines, {alphas:?}"
            );
            assert!(
                alphas.iter().all(|&a| a < 0x90),
                "{mode:?}: both translucent, {alphas:?}"
            );
        }
    }

    /// A label inked onto the clear strip keeps its anti-aliased edges as partial ink, so the
    /// glow laid under it shows through them.
    #[test]
    fn over_glass_a_light_labels_edges_are_partial_ink() {
        crate::pins::fonts();
        let theme = crate::interfaces::theme_with(
            crate::interface::Interface::Glass,
            Default::default(),
            false,
            &crate::glass::Settings {
                mode: crate::glass::Mode::Light,
                ..Default::default()
            },
        );
        let text = TextRenderer::load(&theme.fonts);
        let ink = crate::look::ink_on_glass(&theme).expect("Glass inks over glass");
        let px = theme.fonts.size_px;
        let r = Rect::new(0, 0, FOLDERS_W, BIG_HEIGHT);
        let tb = ToolBar {
            items: vec![button(FOLDERS, Some("Folders"), true)],
            hot: None,
            pressed: None,
            latched: None,
            big: true,
            more_hot: false,
            more_held: false,
        };
        let mut c = Canvas::new(FOLDERS_W as u32, BIG_HEIGHT as u32);
        draw_over_glass(&mut c, &text, &theme.paint(), &tb, r, &[r], ink, px);
        let alpha = |p: &u32| p >> 24;
        let partial = c.pixels.iter().filter(|p| (1..0xFF).contains(&alpha(p)));
        assert!(partial.count() > 0, "the label's edges are partial ink");
        let premul = |a: u32, ch: u8| u32::from(ch) * a / 0xFF;
        for &p in c.pixels.iter().filter(|p| alpha(p) > 0) {
            let a = alpha(&p);
            let want = a << 24 | premul(a, ink.r) << 16 | premul(a, ink.g) << 8 | premul(a, ink.b);
            assert_eq!(p, want, "every label pixel is the ink at its coverage");
        }
        crate::look::glow_on_glass(&mut c, &theme, r);
        let got = [("Glass Light".to_string(), crate::pins::fnv(&c))];
        crate::pins::check("toolbar_glass_label", &got);
    }

    #[test]
    fn over_glass_a_label_at_rest_takes_the_glass_ink() {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
        let text = renderer();
        let ink = Color::rgb(0xFF, 0x00, 0xFF);
        let r = Rect::new(0, 0, FOLDERS_W, BIG_HEIGHT);
        let inked = |hot: Option<usize>| {
            let tb = ToolBar {
                items: vec![button(FOLDERS, Some("Folders"), true)],
                hot,
                pressed: None,
                latched: None,
                big: true,
                more_hot: false,
                more_held: false,
            };
            let mut c = Canvas::new(FOLDERS_W as u32, BIG_HEIGHT as u32);
            draw_over_glass(&mut c, &text, &theme.paint(), &tb, r, &[r], ink, 11);
            c.pixels.contains(&ink.argb())
        };
        assert!(inked(None), "at rest the label is in the glass ink");
        assert!(!inked(Some(0)), "on its lit face it keeps the button's");
    }

    #[test]
    fn over_glass_a_disabled_button_greys_its_ink_and_its_icon_and_fades_the_icon_less() {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
        let p = theme.paint();
        let text = renderer();
        let ink = Color::rgb(0, 0, 0);
        let greyed = Color::rgb(0x66, 0x66, 0x66);
        assert_eq!(
            crate::look::greyed_on_glass(&p, ink),
            greyed,
            "3/5 from the white glow"
        );
        let red = Color::rgb(0xFF, 0, 0);
        let mut icon = Canvas::new(BIG_ICON as u32, BIG_ICON as u32);
        icon.fill_rect(icon.bounds(), red);
        let tb = ToolBar {
            items: vec![Item::DropButton {
                id: BACK,
                icon: Some(icon),
                label: Some("Back".into()),
                enabled: false,
            }],
            hot: None,
            pressed: None,
            latched: None,
            big: true,
            more_hot: false,
            more_held: false,
        };
        let r = Rect::new(0, 0, 80, BIG_HEIGHT);
        let rects = layout(&tb, &text, 11, r, &theme.controls());
        let mut c = Canvas::new(80, BIG_HEIGHT as u32);
        draw_over_glass(&mut c, &text, &p, &tb, r, &rects, ink, 11);
        let (mut red_px, mut faded) = (Canvas::new(1, 1), Canvas::new(1, 1));
        red_px.fill_rect(red_px.bounds(), red);
        faded.blit_over_greyed(0, 0, &red_px, 2, 3);
        let shown = c.pixels.iter().filter(|&&px| px == faded.pixels[0]).count();
        assert_eq!(
            shown,
            (BIG_ICON * BIG_ICON) as usize,
            "the icon shows in greys at two thirds"
        );
        let inks: std::collections::BTreeSet<u32> = c
            .pixels
            .iter()
            .copied()
            .filter(|&px| px >> 24 == 0xFF)
            .collect();
        assert_eq!(
            inks,
            [greyed.argb()].into(),
            "label and arrow in the greyed ink, with no etch"
        );
    }

    #[test]
    fn a_label_greys_when_its_button_is_disabled() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = renderer();
        let ink = |enabled: bool| {
            let tb = ToolBar {
                items: vec![button(FOLDERS, Some("Folders"), enabled)],
                hot: None,
                pressed: None,
                latched: None,
                big: true,
                more_hot: false,
                more_held: false,
            };
            let r = Rect::new(0, 0, FOLDERS_W, BIG_HEIGHT);
            let mut c = Canvas::new(FOLDERS_W as u32, BIG_HEIGHT as u32);
            c.fill_rect(c.bounds(), cs.button_face);
            draw(
                &mut c,
                &text,
                &classic_paint(cs, 1),
                &tb,
                r,
                &layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC),
                11,
            );
            let mut seen = std::collections::BTreeSet::new();
            for x in BIG_PAD + BIG_ICON..FOLDERS_W {
                for y in 0..BIG_HEIGHT {
                    let p = c.get(x, y);
                    if p != cs.button_face.argb() {
                        seen.insert(p);
                    }
                }
            }
            seen
        };
        assert!(ink(true).contains(&cs.button_text.argb()));
        assert!(ink(false).contains(&cs.gray_text.argb()));
        assert!(!ink(false).contains(&cs.button_text.argb()));
    }

    fn blue_folders(
        v: crate::blue::Variant,
        enabled: bool,
        hot: bool,
        pressed: bool,
        latched: bool,
    ) -> Canvas {
        let theme = crate::interfaces::blue_theme(v);
        let text = renderer();
        let tb = ToolBar {
            items: vec![button(FOLDERS, Some("Folders"), enabled)],
            hot: hot.then_some(0),
            pressed: pressed.then_some(0),
            latched: latched.then_some(0),
            big: true,
            more_hot: false,
            more_held: false,
        };
        let r = Rect::new(0, 0, FOLDERS_W, BIG_HEIGHT);
        let mut c = Canvas::new(FOLDERS_W as u32, BIG_HEIGHT as u32);
        c.fill_rect(c.bounds(), crate::theme::Color::rgb(1, 2, 3));
        draw(
            &mut c,
            &text,
            &theme.paint(),
            &tb,
            r,
            &layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC),
            11,
        );
        c
    }

    fn label_inks(c: &Canvas) -> std::collections::BTreeSet<u32> {
        (BIG_PAD + BIG_ICON..FOLDERS_W - 4)
            .flat_map(|x| (4..BIG_HEIGHT - 4).map(move |y| (x, y)))
            .map(|(x, y)| c.get(x, y))
            .collect()
    }

    #[test]
    fn a_blue_button_at_rest_leaves_the_band_to_the_rebar() {
        let c = blue_folders(crate::blue::Variant::Blue, true, false, false, false);
        for (x, y) in [(0, 0), (FOLDERS_W - 1, BIG_HEIGHT - 1), (2, 15)] {
            assert_eq!(c.get(x, y), 0xFF010203, "at {x},{y}");
        }
    }

    #[test]
    fn blue_labels_take_the_held_and_greyed_inks() {
        use crate::blue::Variant;
        let held = label_inks(&blue_folders(Variant::Blue, true, true, true, false));
        assert!(held.contains(&0xFFFFFFFF), "a held label is white");
        assert!(!held.contains(&0xFF000000), "and not black");
        for v in [
            Variant::Blue,
            Variant::Olive,
            Variant::Silver,
            Variant::Steel,
        ] {
            let grey = v.scheme().inks.toolbar_disabled.argb();
            let greyed = label_inks(&blue_folders(v, false, false, false, false));
            assert!(greyed.contains(&grey), "{v:?}: the greyed ink");
            assert!(greyed.contains(&0xFFFFFFFF), "{v:?}: the white etch");
            assert!(!greyed.contains(&0xFF000000), "{v:?}: no black");
        }
        let latched = label_inks(&blue_folders(Variant::Blue, true, false, false, true));
        assert!(latched.contains(&0xFF000000), "a latched label stays black");
        for v in [Variant::Slate, Variant::Sapphire, Variant::Obsidian] {
            let held = label_inks(&blue_folders(v, true, true, true, false));
            assert!(held.contains(&0xFF000000), "{v:?}: a held label is black");
        }
    }

    #[test]
    fn a_blue_latched_label_moves_a_pixel() {
        use crate::blue::Variant;
        let pen = |c: &Canvas| {
            (BIG_PAD + BIG_ICON..FOLDERS_W)
                .find(|&x| (0..BIG_HEIGHT).any(|y| c.get(x, y) == 0xFF000000))
                .expect("the label inks black")
        };
        let rest = pen(&blue_folders(Variant::Blue, true, false, false, false));
        let latched = pen(&blue_folders(Variant::Blue, true, false, false, true));
        assert_eq!(latched, rest + 1);
    }

    #[test]
    fn a_blue_greyed_arrow_is_flat_grey() {
        let theme = crate::interfaces::blue_theme(crate::blue::Variant::Blue);
        let text = renderer();
        let tb = ToolBar {
            items: vec![drop_button(VIEWS, None, false)],
            hot: None,
            pressed: None,
            latched: None,
            big: true,
            more_hot: false,
            more_held: false,
        };
        let r = Rect::new(0, 0, VIEWS_W, BIG_HEIGHT);
        let mut c = Canvas::new(VIEWS_W as u32, BIG_HEIGHT as u32);
        c.fill_rect(c.bounds(), crate::theme::Color::rgb(1, 2, 3));
        draw(
            &mut c,
            &text,
            &theme.paint(),
            &tb,
            r,
            &layout(&tb, &text, 11, r, &ControlMetrics::CLASSIC),
            11,
        );
        let inked: Vec<u32> = (0..VIEWS_W)
            .flat_map(|x| (0..BIG_HEIGHT).map(move |y| (x, y)))
            .map(|(x, y)| c.get(x, y))
            .filter(|&p| p != 0xFF010203)
            .collect();
        assert_eq!(inked.len(), 9, "a 5-3-1 arrow");
        let grey = crate::blue::Variant::Blue
            .scheme()
            .inks
            .toolbar_drop_disabled
            .argb();
        assert!(inked.iter().all(|&p| p == grey));
    }

    /// Writes `target/toolbar-preview.png` for a visual check.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_toolbar() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = renderer();
        let rb = crate::controls::rebar::Rebar {
            bands: vec![
                crate::controls::rebar::Band { height: 22 },
                crate::controls::rebar::Band { height: BIG_HEIGHT },
                crate::controls::rebar::Band { height: 22 },
            ],
        };
        let r = Rect::new(
            0,
            1,
            400,
            crate::controls::rebar::height(&rb, &crate::metrics::RebarMetrics::CLASSIC),
        );
        let mut c = Canvas::new(
            400,
            (crate::controls::rebar::height(&rb, &crate::metrics::RebarMetrics::CLASSIC) + 1)
                as u32,
        );
        c.fill_rect(c.bounds(), cs.button_face);
        crate::controls::rebar::draw(&mut c, &classic_paint(cs, 1), &rb, r);
        let tb = explorer_strip();
        let band =
            crate::controls::rebar::layout(&rb, r, &crate::metrics::RebarMetrics::CLASSIC)[1];
        let rects = layout(&tb, &text, 11, band, &ControlMetrics::CLASSIC);
        assert_eq!(rects[0].x, 1, "the first item's frame starts at x 1");
        draw(&mut c, &text, &classic_paint(cs, 1), &tb, band, &rects, 11);
        crate::raster::write_preview(&c, "toolbar-preview.png");
    }
}
