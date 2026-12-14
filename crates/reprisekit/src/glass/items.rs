//! Glass's item boxes and tree expanders.
//!
//! A list, tree or icon view item stands in a light box rounded over 3 px with
//! the text in the window's text colour: a 1 px outline, a 1 px line inside it
//! and a fill, the line and fill shading down the box. Five boxes: under the
//! pointer (B6D1FB round a near-white fill), selected (81A5DC round EAF3FE to
//! CDE1FE), selected and hot or focused (7A9BCD round DBE9FC to BFD7FC), selected
//! without the focus (D8D7D8 round F7F8F8 to E3E4E4), and the focus alone (the
//! 7A9BCD outline round a white line, nothing inside).
//!
//! A places bar tile lights, is selected and is selected under the pointer with the same
//! boxes; held, it sinks into a grey box (A6A7A7 round 8C8D8D to CFCFCF, a CACBCB to E6E6E6
//! fill).
//!
//! A desktop icon stands in a see-through box, so the wallpaper shows through: faint under the
//! pointer, blue when selected (outline at 90%, line at 83%, fill at 75%) and stronger when
//! also under the pointer or focused, grey while the desktop lacks the keyboard, and the
//! outline alone round the focused icon. Dark Glass draws them in its lists' darker blues.
//!
//! A tree's expander is a triangle: hollow grey pointing right when collapsed,
//! filled near-black pointing down-right when expanded, either cyan with a soft
//! glow under the pointer.

use std::borrow::Cow;

use super::glyph::{Mark, Piece};
use super::panel::{self, Fade, LightBox};
use crate::raster::{Canvas, Insets};
use crate::shape::{centre, draw, over, premul, scale, smooth};
use crate::style::{Layout, Part, PartImage, State};
use crate::theme::Color;

const fn ink(v: u32, a: u8) -> (Color, u8) {
    (Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8), a)
}

pub(super) const fn opaque(outline: u32, line: (u32, u32), fill: (u32, u32)) -> LightBox {
    LightBox {
        outline: ink(outline, 255),
        line: Some((ink(line.0, 255), ink(line.1, 255))),
        fill: (ink(fill.0, 255), ink(fill.1, 255)),
        radius: 3.0,
        fade: Fade::Ring,
    }
}

const HOT: LightBox = opaque(0xB6D1FB, (0xFCFDFE, 0xF1F6FE), (0xFAFBFD, 0xEAF2FD));
const SELECTED: LightBox = opaque(0x81A5DC, (0xF0F6FE, 0xDDEBFE), (0xEAF3FE, 0xCDE1FE));
const SELECTED_HOT: LightBox = opaque(0x7A9BCD, (0xEAF3FD, 0xDAE7FD), (0xDBE9FC, 0xBFD7FC));
const SELECTED_DIM: LightBox = opaque(0xD8D7D8, (0xFAF9FB, 0xEFEEEF), (0xF7F8F8, 0xE3E4E4));
const PRESSED: LightBox = opaque(0xA6A7A7, (0x8C8D8D, 0xCFCFCF), (0xCACBCB, 0xE6E6E6));
const DARK_HOT: LightBox = opaque(0x4C6584, (0x40464E, 0x393E45), (0x3B4048, 0x353A41));
pub(super) const DARK_SELECTED: LightBox =
    opaque(0x3A78C4, (0x2D4D74, 0x264366), (0x28476C, 0x203B5C));
pub(super) const DARK_SELECTED_HOT: LightBox =
    opaque(0x5E9DE8, (0x3A6494, 0x325887), (0x345D8C, 0x2B507C));
/// A lit list row: lighter than [`DARK_HOT`], as the list under it is lighter than the places bar.
const DARK_ROW_HOT: LightBox = opaque(0x56708F, (0x4A5058, 0x434951), (0x434850, 0x3D424A));
/// A selection without the focus: a grey box lighter than [`DARK_ROW_HOT`], so the picked row
/// stays easy to find once the focus leaves the list and reads above the one under the pointer.
pub(super) const DARK_SELECTED_DIM: LightBox =
    opaque(0x7C8188, (0x60656C, 0x585D64), (0x5A5F66, 0x51565D));
const FOCUS: LightBox = LightBox {
    outline: ink(0x7A9BCD, 255),
    line: Some((ink(0xFFFFFF, 128), ink(0xFFFFFF, 128))),
    fill: (ink(0xFFFFFF, 0), ink(0xFFFFFF, 0)),
    radius: 3.0,
    fade: Fade::Ring,
};
/// The focus alone on a dark list: the blue of [`DARK_SELECTED_HOT`]'s outline round a faint
/// line, nothing inside.
const DARK_FOCUS: LightBox = LightBox {
    outline: ink(0x5E9DE8, 255),
    line: Some((ink(0xFFFFFF, 24), ink(0xFFFFFF, 24))),
    ..FOCUS
};

const fn glassy(outline: (u32, u8), line: (u32, u32, u8), fill: (u32, u32, u8)) -> LightBox {
    LightBox {
        outline: ink(outline.0, outline.1),
        line: Some((ink(line.0, line.2), ink(line.1, line.2))),
        fill: (ink(fill.0, fill.2), ink(fill.1, fill.2)),
        radius: 3.0,
        fade: Fade::Ring,
    }
}

/// A desktop look's see-through boxes, one per state.
struct DeskBoxes {
    hot: LightBox,
    selected: LightBox,
    selected_hot: LightBox,
    selected_dim: LightBox,
    focus: LightBox,
}

/// A selected icon reads as [`SELECTED`] over white: a 739CD8 outline at 90%, an EEF6FF line
/// at 83% shading to D8E8FF, and an E5F0FF fill at 75% shading to BED8FF.
const DESK: DeskBoxes = DeskBoxes {
    hot: glassy(
        (0x9DBEF0, 200),
        (0xF6FAFF, 0xE8F1FF, 150),
        (0xF2F7FF, 0xDDEAFF, 110),
    ),
    selected: glassy(
        (0x739CD8, 230),
        (0xEEF6FF, 0xD8E8FF, 212),
        (0xE5F0FF, 0xBED8FF, 191),
    ),
    selected_hot: glassy(
        (0x5E88C8, 240),
        (0xE6F0FF, 0xCCE0FF, 220),
        (0xD9E9FF, 0xAECDFF, 205),
    ),
    selected_dim: glassy(
        (0xB9B9B9, 210),
        (0xF7F7F7, 0xE6E6E6, 190),
        (0xF0F0F0, 0xD6D6D6, 160),
    ),
    focus: glassy(
        (0x739CD8, 230),
        (0xFFFFFF, 0xFFFFFF, 110),
        (0xFFFFFF, 0xFFFFFF, 0),
    ),
};

/// Dark Glass's desktop boxes, in the blues and grey of its list boxes ([`DARK`]).
const DARK_DESK: DeskBoxes = DeskBoxes {
    hot: glassy(
        (0x6F8DB3, 200),
        (0x4E5866, 0x454F5C, 150),
        (0x46505D, 0x3D4653, 120),
    ),
    selected: glassy(
        (0x4F8CD6, 230),
        (0x325A88, 0x2A4E78, 212),
        (0x2D5180, 0x244470, 191),
    ),
    selected_hot: glassy(
        (0x6FA8EE, 240),
        (0x3D6A9E, 0x345E90, 220),
        (0x376394, 0x2D5584, 205),
    ),
    selected_dim: glassy(
        (0x7C8188, 210),
        (0x60656C, 0x585D64, 190),
        (0x5A5F66, 0x51565D, 160),
    ),
    focus: glassy(
        (0x5E9DE8, 230),
        (0xFFFFFF, 0xFFFFFF, 60),
        (0xFFFFFF, 0xFFFFFF, 0),
    ),
};

impl DeskBoxes {
    /// [`Part::DesktopItem`] in the list items' states.
    fn part(&self, d: i32) -> PartImage {
        boxes(
            &[
                (&self.hot, State::Hot),
                (&self.selected, State::Checked),
                (&self.selected_hot, State::CheckedHot),
                (&self.selected_dim, State::Inactive),
                (&self.focus, State::Focused),
            ],
            d,
        )
    }
}

/// The boxes' art: 10 px wide, stretching past the rounded corners; 70 rows,
/// the tallest box (an icon cell), so a shorter one samples the shading down.
const BOX_W: i32 = 10;
const BOX_H: i32 = 70;
const BOX_GRID: Insets = Insets::new(4, 4, 4, 4);

/// A look's item boxes, one per state. With `remap_held`, `pressed` is a light box drawn
/// through the dark remap.
pub(super) struct Boxes {
    /// A places tile under the pointer.
    pub hot: LightBox,
    /// A list or tree row under the pointer.
    pub row_hot: LightBox,
    pub selected: LightBox,
    pub selected_hot: LightBox,
    pub selected_dim: LightBox,
    pub focus: LightBox,
    pub pressed: LightBox,
    pub remap_held: bool,
}

const LIGHT: Boxes = Boxes {
    hot: HOT,
    row_hot: HOT,
    selected: SELECTED,
    selected_hot: SELECTED_HOT,
    selected_dim: SELECTED_DIM,
    focus: FOCUS,
    pressed: PRESSED,
    remap_held: false,
};

/// Dark Glass's boxes: the remap turns the light blue boxes into near-black ones alike, so
/// the lit and selected boxes take their own blues, each lighter and bluer than the last, and
/// the focus alone a light blue outline.
const DARK: Boxes = Boxes {
    hot: DARK_HOT,
    row_hot: DARK_ROW_HOT,
    selected: DARK_SELECTED,
    selected_hot: DARK_SELECTED_HOT,
    selected_dim: DARK_SELECTED_DIM,
    focus: DARK_FOCUS,
    pressed: PRESSED,
    remap_held: true,
};

impl Boxes {
    fn lit(&self, b: &LightBox, d: i32) -> Canvas {
        panel::light_box(b, BOX_W, BOX_H, d)
    }

    /// The held tile's box.
    fn held(&self, d: i32) -> Canvas {
        match self.remap_held {
            true => remapped(&self.pressed, d),
            false => self.lit(&self.pressed, d),
        }
    }

    /// The list and tree rows' boxes ([`Part::ListItem`]).
    pub fn items(&self, d: i32) -> PartImage {
        stack(
            vec![
                (self.lit(&self.row_hot, d), State::Hot),
                (self.lit(&self.selected, d), State::Checked),
                (self.lit(&self.selected_hot, d), State::CheckedHot),
                (self.lit(&self.selected_dim, d), State::Inactive),
                (self.lit(&self.focus, d), State::Focused),
            ],
            d,
        )
    }

    /// The places bar's tiles ([`Part::PlacesTile`]), standing 1 px in from the bar's sides.
    pub fn tiles(&self, d: i32) -> PartImage {
        stack(
            vec![
                (self.lit(&self.hot, d), State::Hot),
                (self.lit(&self.selected, d), State::Checked),
                (self.lit(&self.selected_hot, d), State::CheckedHot),
                (self.held(d), State::Pressed),
            ],
            d,
        )
        .outset(Insets::new(-1, 0, -1, 0))
    }
}

fn boxes(boxes: &[(&LightBox, State)], d: i32) -> PartImage {
    stack(
        boxes
            .iter()
            .map(|&(b, state)| (panel::light_box(b, BOX_W, BOX_H, d), state))
            .collect(),
        d,
    )
}

fn stack(boxes: Vec<(Canvas, State)>, d: i32) -> PartImage {
    let mut a = Canvas::new((BOX_W * d) as u32, (BOX_H * d * boxes.len() as i32) as u32);
    for (i, (b, _)) in boxes.iter().enumerate() {
        a.blit_over(0, i as i32 * BOX_H * d, b);
    }
    let states: Vec<State> = boxes.iter().map(|b| b.1).collect();
    PartImage::new(a, &states, Layout::Vertical)
        .at_scale(d)
        .sizing(BOX_GRID)
}

/// The expander cell's size: the triangle's middle sits on its pixel
/// (7, 8) ([`Part::TreeExpander`]).
const EXPANDER: i32 = 16;

/// A part's painter at a scale.
type Paint = fn(i32) -> PartImage;

/// The list items' boxes, the tree's expanders and the places bar's tiles, each standing
/// 1 px in from the bar's sides (remapped in dark Glass with the rest of the control art,
/// but for the items and tiles: [`dark_items`], [`dark_places`]), each with its painter.
pub fn painters() -> [(Part, Paint); 3] {
    [
        (Part::ListItem, list_items),
        (Part::TreeExpander, expanders),
        (Part::PlacesTile, places),
    ]
}

#[cfg(test)]
pub fn parts(d: i32) -> [(Part, PartImage); 3] {
    painters().map(|(part, paint)| (part, paint(d)))
}

fn list_items(d: i32) -> PartImage {
    LIGHT.items(d)
}

fn expanders(d: i32) -> PartImage {
    let mut a = Canvas::new((EXPANDER * d) as u32, (4 * EXPANDER * d) as u32);
    let frames = [
        (&COLLAPSED, COLLAPSED_INK, false),
        (&COLLAPSED, HOT_INK, true),
        (&EXPANDED, EXPANDED_INK, false),
        (&EXPANDED, HOT_INK, true),
    ];
    for (i, &(m, ink, hot)) in frames.iter().enumerate() {
        a.blit_over(0, i as i32 * EXPANDER * d, &expander(m, ink, hot, d));
    }
    PartImage::new(
        a,
        &[State::Normal, State::Hot, State::Checked, State::CheckedHot],
        Layout::Vertical,
    )
    .at_scale(d)
}

fn places(d: i32) -> PartImage {
    LIGHT.tiles(d)
}

fn remapped(b: &LightBox, d: i32) -> Canvas {
    let mut c = panel::light_box(b, BOX_W, BOX_H, d);
    for p in &mut c.pixels {
        *p = super::dark::remap_px(*p);
    }
    c
}

/// Dark Glass's list items ([`DARK`]).
pub fn dark_items(d: i32) -> PartImage {
    DARK.items(d)
}

/// Dark Glass's places tiles ([`DARK`]); held keeps the remapped grey box.
pub fn dark_places(d: i32) -> PartImage {
    DARK.tiles(d)
}

/// The desktop icons' boxes.
pub fn desktop_part(d: i32) -> PartImage {
    DESK.part(d)
}

/// Dark Glass's desktop icons' boxes.
pub fn dark_desktop_part(d: i32) -> PartImage {
    DARK_DESK.part(d)
}

/// A collapsed node's triangle: a 1 px outline pointing right, its back
/// down column 5 from row 4 to row 12, its point at (9, 8).
const COLLAPSED: Mark = Mark {
    w: EXPANDER,
    h: EXPANDER,
    pieces: Cow::Borrowed(&[Piece::Line(
        Cow::Borrowed(&[(5.5, 4.5), (9.5, 8.5), (5.5, 12.5), (5.5, 4.5)]),
        1.1,
    )]),
};
/// An expanded node's triangle: solid, pointing down to the right, its
/// right angle at the bottom right of (10, 10), its sides 6 px.
const EXPANDED: Mark = Mark {
    w: EXPANDER,
    h: EXPANDER,
    pieces: Cow::Borrowed(&[Piece::Poly(Cow::Borrowed(&[
        (11.0, 4.6),
        (11.0, 11.0),
        (4.6, 11.0),
    ]))]),
};
/// The collapsed triangle's grey, the expanded one's near-black, and
/// either's cyan under the pointer.
const COLLAPSED_INK: Color = Color::rgb(0x7C, 0x7D, 0x7D);
const EXPANDED_INK: Color = Color::rgb(0x24, 0x25, 0x25);
const HOT_INK: Color = Color::rgb(0x17, 0xB8, 0xF7);
/// The glow round a triangle under the pointer: its cyan at this alpha
/// beside the triangle, gone this many px out.
const GLOW_PEAK: f64 = 0.16;
const GLOW_REACH: f64 = 4.5;

fn expander(m: &Mark, ink: Color, hot: bool, d: i32) -> Canvas {
    let ink = premul(ink, 0xFF);
    draw(EXPANDER, EXPANDER, d, |x, y| {
        let (x, y) = (x as i32, y as i32);
        let top = scale(ink, m.cover(x, y, d, 0.0));
        if !hot {
            return top;
        }
        let out = m.dist(centre(x, d) + 0.5, centre(y, d) + 0.5).max(0.0);
        over(
            top,
            scale(ink, GLOW_PEAK * (1.0 - smooth(out / GLOW_REACH))),
        )
    })
}

#[cfg(test)]
mod tests {
    use crate::controls::iconview::{self, CellMark};
    use crate::controls::listview::{self, Column, ListView, Row};
    use crate::controls::treeview::{self, Node, Style as TreeStyle, TreeView};
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::look::widgets::item::Mark;
    use crate::raster::{Canvas, Rect};
    use crate::text::TextRenderer;
    use crate::theme::{Color, FontConfig, Theme};

    fn rgb(v: u32) -> u32 {
        0xFF00_0000 | v
    }

    fn near(what: &str, got: u32, want: u32, tol: i32) {
        let d = [16, 8, 0]
            .iter()
            .map(|sh| ((got >> sh) & 0xFF) as i32 - ((want >> sh) & 0xFF) as i32)
            .map(i32::abs)
            .max()
            .unwrap_or(0);
        assert!(d <= tol, "{what}: {got:08X}, want {want:06X} within {tol}");
    }

    fn text() -> TextRenderer {
        TextRenderer::load(&FontConfig::default())
    }

    /// A two-column list of six rows, `set` applied, drawn at (10, 10)
    /// 260x150 on white; returns the canvas and the rows' top and the
    /// body's left edge.
    fn list(theme: &Theme, set: impl Fn(&mut ListView)) -> (Canvas, i32, i32) {
        let text = text();
        let mut lv = ListView {
            columns: vec![Column::new("Name", 120), Column::new("Size", 60)],
            rows: (0..6)
                .map(|i| Row {
                    icon: None,
                    cells: vec![format!("Item {i}"), format!("{i} KB")],
                })
                .collect(),
            ..ListView::default()
        };
        set(&mut lv);
        let mut c = Canvas::new(280, 170);
        c.fill_rect(c.bounds(), Color::rgb(0xFF, 0xFF, 0xFF));
        let lay = listview::layout(
            &lv,
            Rect::new(10, 10, 260, 150),
            &theme.look.controls_at_100(),
        );
        let px = theme.fonts.size_px;
        listview::draw(&mut c, &text, &theme.paint(), &lv, &lay, lv.bars.lit(), px);
        (c, lay.body.y, lay.body.x)
    }

    /// The Folders tree: Desktop open over Documents (holding a folder)
    /// and Music, Music selected; `set` applied, drawn at (10, 10) 180x120.
    fn tree(
        theme: &Theme,
        set: impl Fn(&mut TreeView, &treeview::Layout),
    ) -> (Canvas, treeview::Layout) {
        let text = text();
        let mut desk = Node::new("Desktop", true);
        desk.expanded = true;
        let mut docs = Node::new("Documents", true);
        docs.children.push(Node::new("Letters", false));
        desk.children.push(docs);
        desk.children.push(Node::new("Music", true));
        let mut tv = TreeView::new(vec![desk], TreeStyle::Explorer);
        tv.selected = Some(vec![0, 1]);
        let px = theme.fonts.size_px;
        let lay = treeview::layout(
            &tv,
            &text,
            px,
            Rect::new(10, 10, 180, 120),
            &theme.look.controls_at_100(),
        );
        set(&mut tv, &lay);
        let mut c = Canvas::new(200, 140);
        c.fill_rect(c.bounds(), Color::rgb(0xFF, 0xFF, 0xFF));
        treeview::draw(&mut c, &text, &theme.paint(), &tv, &lay, tv.bars.lit(), px);
        (c, lay)
    }

    /// Row `i`'s top in a [`list`] whose rows start at `top`.
    fn row_y(top: i32, i: usize) -> i32 {
        top + i as i32 * listview::ROW_H
    }

    /// Whether row `i`'s name has ink of `v` in it.
    fn inked(c: &Canvas, top: i32, i: usize, left: i32, v: u32) -> bool {
        let y = row_y(top, i);
        (y + 3..y + 14).any(|y| (left + 20..left + 60).any(|x| c.get(x, y) == rgb(v)))
    }

    /// Each state boxes the row from the first column to the body's
    /// right edge, a row past its foot, with its outline along the top,
    /// its line under that and its fill shading down; the names stay
    /// black.
    #[test]
    fn a_list_boxes_each_state_across_the_row() {
        let theme = theme_for(Interface::Glass);
        let (c, top, left) = list(&theme, |lv| {
            lv.selection.set.extend([0, 3]);
            lv.selection.focus = Some(3);
            lv.hot = Some(1);
        });
        let x = left + 150;
        // Row 0: selected, not the lead.
        assert_eq!(c.get(x, row_y(top, 0)), rgb(0x81A5DC), "selected outline");
        near("selected line", c.get(x, row_y(top, 0) + 1), 0xF0F6FE, 2);
        near("selected fill", c.get(x, row_y(top, 0) + 2), 0xEAF3FE, 2);
        near(
            "selected fill foot",
            c.get(x, row_y(top, 0) + 15),
            0xCDE1FE,
            2,
        );
        // Row 1: hot; its outline takes the row it shares with row 0.
        assert_eq!(c.get(x, row_y(top, 1)), rgb(0xB6D1FB), "hot outline");
        near("hot fill", c.get(x, row_y(top, 1) + 2), 0xFAFBFD, 2);
        // Row 3: the selected lead.
        assert_eq!(c.get(x, row_y(top, 3)), rgb(0x7A9BCD), "lead outline");
        near("lead fill", c.get(x, row_y(top, 3) + 2), 0xDBE9FC, 2);
        assert_eq!(
            c.get(x, row_y(top, 4)),
            rgb(0x7A9BCD),
            "a row past its foot"
        );
        // Row 5: nothing.
        assert_eq!(c.get(x, row_y(top, 5) + 2), rgb(0xFFFFFF), "a plain row");
        // The box starts on the first column, its corner rounded.
        assert_eq!(c.get(left, row_y(top, 3) + 8), rgb(0x7A9BCD), "left edge");
        assert_ne!(c.get(left, row_y(top, 3)), rgb(0x7A9BCD), "rounded corner");
        for i in [0, 1, 3] {
            assert!(inked(&c, top, i, left, 0x000000), "row {i}'s name is black");
            assert!(
                !inked(&c, top, i, left, 0xFFFFFF),
                "row {i}'s name is not white"
            );
        }
    }

    /// A list without the focus, or in an inactive window, greys its
    /// selection; the focus alone is the lead's outline round a white
    /// line with the window showing inside.
    #[test]
    fn a_list_without_the_focus_greys_and_the_focus_alone_is_an_outline() {
        let mut theme = theme_for(Interface::Glass);
        let (c, top, left) = list(&theme, |lv| {
            lv.selection.set.insert(0);
            lv.selection.focus = Some(2);
            lv.focus_ring = true;
            lv.inactive = true;
        });
        let x = left + 150;
        assert_eq!(
            c.get(x, row_y(top, 0)),
            rgb(0xD8D7D8),
            "unfocused selection"
        );
        near("unfocused fill", c.get(x, row_y(top, 0) + 2), 0xF7F8F8, 2);
        assert_eq!(c.get(x, row_y(top, 2)), rgb(0x7A9BCD), "focus outline");
        // A face wider than the default UI face reaches the point with the row's size.
        crate::pins::fonts();
        assert_eq!(c.get(x, row_y(top, 2) + 8), rgb(0xFFFFFF), "nothing inside");
        theme.active = false;
        let (c, top, _) = list(&theme, |lv| {
            lv.selection.set.insert(0);
            lv.selection.focus = Some(0);
        });
        assert_eq!(c.get(x, row_y(top, 0)), rgb(0xD8D7D8), "inactive window");
    }

    /// The tree boxes its rows across the body: the selection in the
    /// lighter blue, the darker one under the pointer, grey without the
    /// focus. Its expanders are hidden while the tree lacks both the
    /// focus and the pointer and show as grey triangles otherwise, the
    /// one under the pointer cyan; no Classic box is drawn.
    #[test]
    fn the_tree_boxes_rows_and_shows_triangles_while_the_pointer_is_in() {
        let theme = theme_for(Interface::Glass);
        let row = |lay: &treeview::Layout, i: i32| lay.body.y + i * 17;
        let tri = |c: &Canvas, lay: &treeview::Layout, i: i32| {
            (row(lay, i)..row(lay, i) + 17)
                .flat_map(|y| (lay.body.x..lay.body.x + 30).map(move |x| (x, y)))
                .map(|(x, y)| c.get(x, y))
                .collect::<Vec<u32>>()
        };
        let grey = |v: u32| {
            let (r, g, b) = ((v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF);
            r == g && g == b && r < 0xC0
        };
        let (c, lay) = tree(&theme, |tv, _| tv.inactive = true);
        assert_eq!(
            c.get(lay.body.x + 120, row(&lay, 2)),
            rgb(0xD8D7D8),
            "unfocused"
        );
        assert!(!tri(&c, &lay, 1).iter().any(|&v| grey(v)), "no expander");
        let (c, lay) = tree(&theme, |_, _| {});
        assert_eq!(
            c.get(lay.body.x + 120, row(&lay, 2)),
            rgb(0x81A5DC),
            "selection"
        );
        assert!(
            tri(&c, &lay, 1).iter().any(|&v| grey(v)),
            "the focus shows them"
        );
        let (c, lay) = tree(&theme, |tv, lay| {
            tv.inactive = true;
            tv.track(lay, lay.body.x + 120, lay.body.y + 2 * 17 + 8);
        });
        assert_eq!(
            c.get(lay.body.x + 120, row(&lay, 2)),
            rgb(0x7A9BCD),
            "selected, hot"
        );
        assert!(
            tri(&c, &lay, 1).iter().any(|&v| grey(v)),
            "Documents' triangle"
        );
        let (c, lay) = tree(&theme, |tv, lay| {
            let mid = lay.body.y + 17 + 8;
            let x = (lay.body.x..lay.body.x + 40)
                .find(|&x| tv.hit(lay, x, mid) == treeview::Hit::Expander(1))
                .expect("Documents has an expander");
            tv.track(lay, x, mid);
        });
        assert_eq!(
            c.get(lay.body.x + 120, row(&lay, 1)),
            rgb(0xB6D1FB),
            "hot row"
        );
        let cyan = tri(&c, &lay, 1).iter().any(|&v| {
            let (r, g, b) = ((v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF);
            r < 0x60 && g > 0xB0 && b > 0xE0
        });
        assert!(cyan, "the hot triangle is cyan");
    }

    /// The shell view boxes an icon cell from its top to under the label
    /// and a List entry's icon and name; the names stay black.
    #[test]
    fn the_shell_view_boxes_icon_cells_and_list_entries() {
        use crate::controls::shellview::{self, Mode};
        let theme = theme_for(Interface::Glass);
        let text = text();
        let px = theme.fonts.size_px;
        for mode in [Mode::Icons, Mode::List] {
            // Entry 2 is the selected lead; 3 goes hot.
            let mut sv = shellview::sample(mode, false);
            sv.hot = Some(3);
            let mut c = Canvas::new(460, 220);
            let lay = shellview::layout(
                &sv,
                Rect::new(5, 5, 450, 210),
                &theme.look.controls_at_100(),
            );
            shellview::draw(&mut c, &text, &theme.paint(), &sv, &lay, sv.bars.lit(), px);
            for (i, outline) in [(2, 0x7A9BCD), (3, 0xB6D1FB)] {
                let cell = lay.cells[i];
                // Past a List entry's icon, left of an icon cell's.
                let x = cell.x + 18 - if mode == Mode::Icons { 8 } else { 0 };
                assert_eq!(c.get(x, cell.y), rgb(outline), "{mode:?} {i}: the outline");
                let black = (cell.y..cell.bottom())
                    .any(|y| (cell.x..cell.right()).any(|x| c.get(x, y) == rgb(0)));
                assert!(black, "{mode:?} {i}: the name is black");
            }
        }
    }

    /// The "Computer" desktop cell in `theme` at scale `d` over `bg`, marked `mark`.
    fn desk_cell(theme: &Theme, bg: u32, mark: Mark, d: i32) -> Canvas {
        thread_local!(static TEXT: TextRenderer = text());
        let theme = theme.scaled(d);
        let mut c = Canvas::new(80 * d as u32, 80 * d as u32);
        c.fill_rect(
            c.bounds(),
            Color::rgb((bg >> 16) as u8, (bg >> 8) as u8, bg as u8),
        );
        TEXT.with(|text| {
            iconview::draw_cell_at(
                &mut c,
                (0, 0),
                iconview::Cell::square(iconview::CELL),
                &theme,
                text.for_output(d),
                "Computer",
                None,
                false,
                CellMark {
                    mark,
                    origin: (0, 0),
                },
                None,
                iconview::Ground::Wallpaper,
            )
        });
        c
    }

    const PICKED: Mark = Mark {
        selected: true,
        hot: false,
        lead: false,
        dim: false,
        ring: false,
    };

    /// A selected desktop icon stands in a see-through box over the
    /// wallpaper, from the cell's top to under its label.
    #[test]
    fn a_selected_desktop_icon_stands_in_a_see_through_box() {
        let theme = theme_for(Interface::Glass);
        let black = desk_cell(&theme, 0, PICKED, 1);
        let white = desk_cell(&theme, 0xFFFFFF, PICKED, 1);
        near("outline over black", black.get(37, 0), 0x678CC3, 2);
        near("outline over white", white.get(37, 0), 0x81A5DC, 2);
        near("fill over black", black.get(3, 3), 0xAAB2BD, 3);
        near("fill over white", white.get(3, 3), 0xEBF4FF, 3);
        assert_eq!(black.get(37, 79), rgb(0), "the box ends under the label");
    }

    /// The desktop cell's marks in pin order, each with its name.
    const DESK_MARKS: [(&str, Mark); 8] = [
        (
            "hot",
            Mark {
                selected: false,
                hot: true,
                ..PICKED
            },
        ),
        ("selected", PICKED),
        (
            "selected hot",
            Mark {
                hot: true,
                ..PICKED
            },
        ),
        (
            "selected focused",
            Mark {
                ring: true,
                ..PICKED
            },
        ),
        (
            "selected away",
            Mark {
                dim: true,
                ..PICKED
            },
        ),
        (
            "focused",
            Mark {
                selected: false,
                ring: true,
                ..PICKED
            },
        ),
        (
            "hot focused",
            Mark {
                selected: false,
                hot: true,
                ring: true,
                ..PICKED
            },
        ),
        (
            "selected hot away",
            Mark {
                hot: true,
                dim: true,
                ..PICKED
            },
        ),
    ];

    /// Each desktop mark draws a see-through box of its own in light and dark Glass, except that a
    /// selected icon focused or under the pointer draws one lit box; the wallpaper shows through
    /// every fill, and the focused icon alone keeps the wallpaper inside its outline.
    #[test]
    fn desktop_marks_each_draw_a_see_through_box() {
        let bare = desk_cell(&theme_for(Interface::Glass), 0x3A6EA5, Mark::default(), 1);
        for (look, theme) in [
            ("light", theme_for(Interface::Glass)),
            ("dark", dark_glass()),
        ] {
            let drawn: Vec<Canvas> = (DESK_MARKS.iter())
                .map(|&(_, m)| desk_cell(&theme, 0x3A6EA5, m, 1))
                .collect();
            for (i, (a, c)) in DESK_MARKS.iter().zip(&drawn).enumerate() {
                assert_ne!(c.pixels, bare.pixels, "{look} {}: a box is drawn", a.0);
                for (b, other) in DESK_MARKS.iter().zip(&drawn).skip(i + 1) {
                    // The focus on a selected icon is the box it takes under the pointer, and
                    // under the pointer a selected icon lights whoever has the keyboard.
                    const LIT: [&str; 3] =
                        ["selected hot", "selected focused", "selected hot away"];
                    let same = LIT.contains(&a.0) && LIT.contains(&b.0);
                    assert_eq!(
                        c.pixels == other.pixels,
                        same,
                        "{look}: {a} and {b}",
                        a = a.0,
                        b = b.0
                    );
                }
                let (over_black, over_white) = (
                    desk_cell(&theme, 0, a.1, 1).get(3, 30),
                    desk_cell(&theme, 0xFFFFFF, a.1, 1).get(3, 30),
                );
                match a.0 {
                    "focused" => assert_eq!(
                        c.get(3, 30),
                        bare.get(3, 30),
                        "{look}: no fill inside the ring"
                    ),
                    _ => assert_ne!(
                        over_black, over_white,
                        "{look} {}: the wallpaper shows through",
                        a.0
                    ),
                }
            }
        }
    }

    /// The focus shows only while the desktop has the keyboard: away, a focused icon draws no
    /// box and a selected one the grey box, whether focused or not.
    #[test]
    fn away_from_the_keyboard_the_desktop_focus_goes_and_the_selection_greys() {
        let theme = theme_for(Interface::Glass);
        let cell = |m: Mark| desk_cell(&theme, 0x3A6EA5, m, 1);
        let bare = cell(Mark::default());
        let focused = Mark {
            selected: false,
            ring: true,
            ..PICKED
        };
        assert_eq!(
            cell(Mark {
                dim: true,
                ..focused
            })
            .pixels,
            bare.pixels,
            "no focus box away"
        );
        let away = cell(Mark {
            dim: true,
            ..PICKED
        });
        assert_eq!(
            cell(Mark {
                dim: true,
                ring: true,
                ..PICKED
            })
            .pixels,
            away.pixels
        );
        let fill = away.get(3, 30);
        let (r, b) = ((fill >> 16) & 0xFF, fill & 0xFF);
        assert!(
            r.abs_diff(b) < 0x30,
            "the away box is grey over blue: {fill:08X}"
        );
    }

    /// Dark Glass draws the desktop boxes darker than light Glass does.
    #[test]
    fn dark_glass_draws_darker_desktop_boxes() {
        let lum = |p: u32| [16, 8, 0].map(|sh| (p >> sh) & 0xFF).iter().sum::<u32>();
        for (name, m) in DESK_MARKS.iter().filter(|(n, _)| *n != "focused") {
            let light = desk_cell(&theme_for(Interface::Glass), 0x808080, *m, 1).get(3, 30);
            let dark = desk_cell(&dark_glass(), 0x808080, *m, 1).get(3, 30);
            assert!(
                lum(dark) + 150 < lum(light),
                "{name}: {dark:08X} under {light:08X}"
            );
        }
    }

    /// The desktop marks keep their pixels at scale 1 and 2, light and dark.
    #[test]
    fn desktop_marks_pin_at_scale_1_and_2() {
        let got: Vec<_> = [
            ("light", theme_for(Interface::Glass)),
            ("dark", dark_glass()),
        ]
        .iter()
        .flat_map(|(look, theme)| {
            [1, 2].into_iter().flat_map(move |d| {
                DESK_MARKS.iter().map(move |(name, m)| {
                    (
                        format!("{look} {name} {d}"),
                        fnv(&desk_cell(theme, 0x3A6EA5, *m, d)),
                    )
                })
            })
        })
        .collect();
        crate::pins::check("glass/desktop_marks", &got);
    }

    use crate::pins::fnv;

    /// The expanders are drawn at each scale: 16 px cells, 32 at 2; the
    /// four states distinct; the collapsed outline grey with whole pixels
    /// down its back, the expanded triangle near-black, the hot ones cyan
    /// in a faint glow; soft along their slants at 2.
    #[test]
    fn the_expanders_are_drawn_at_each_scale() {
        use crate::style::{Part, State};
        let states = [State::Normal, State::Hot, State::Checked, State::CheckedHot];
        for d in [1, 2] {
            let [_, (p, img), _] = super::parts(d);
            assert_eq!(p, Part::TreeExpander);
            assert_eq!(img.scale, d);
            let frames: Vec<Canvas> = states
                .iter()
                .map(|&s| img.atlas.copy_rect(img.frame(s)))
                .collect();
            for f in &frames {
                assert_eq!((f.width, f.height), (16 * d as u32, 16 * d as u32));
            }
            for i in 0..4 {
                for j in i + 1..4 {
                    assert_ne!(
                        fnv(&frames[i]),
                        fnv(&frames[j]),
                        "{:?} vs {:?}",
                        states[i],
                        states[j]
                    );
                }
            }
            let (x, y) = (5 * d, 8 * d);
            assert_eq!(frames[0].get(x, y), rgb(0x7C7D7D), "the collapsed back");
            assert_eq!(frames[0].get(7 * d, 8 * d), 0, "hollow");
            assert_eq!(
                frames[2].get(10 * d, 8 * d),
                rgb(0x242525),
                "the expanded side"
            );
            assert_eq!(frames[1].get(x, y), rgb(0x17B8F7), "hot cyan");
            let glow = frames[1].get(2 * d, 8 * d) >> 24;
            assert!(glow > 0 && glow < 0x40, "the glow beside it: {glow:#x}");
            assert_eq!(frames[1].get(0, 0), 0, "the glow fades out");
            if d == 2 {
                for f in [&frames[0], &frames[2]] {
                    let soft = (0..32)
                        .flat_map(|y| (0..32).map(move |x| (x, y)))
                        .any(|(x, y)| (1..0xFF).contains(&(f.get(x, y) >> 24)));
                    assert!(soft, "soft slants at 2");
                }
            }
        }
    }

    // The states places_tiles and rows_in draw, in order.
    const TILE_STATES: [&str; 5] = ["plain", "hot", "selected", "selected hot", "held"];
    const ROW_STATES: [&str; 6] = [
        "bare",
        "hot",
        "selected",
        "selected hot",
        "inactive",
        "focused",
    ];

    /// Each of `drawn` at scale `d` keyed by its state, for a pin file.
    fn keyed(states: &[&str], d: i32, drawn: Vec<Canvas>) -> Vec<(String, u64)> {
        assert_eq!(states.len(), drawn.len());
        states
            .iter()
            .zip(drawn)
            .map(|(s, c)| (format!("{s} {d}"), fnv(&c)))
            .collect()
    }

    /// The expanders keep their pixels at scale 1 and 2.
    #[test]
    fn expanders_pin_at_scale_1_and_2() {
        let got = [1, 2].map(|d| (format!("{d}"), fnv(&super::parts(d)[1].1.atlas)));
        crate::pins::check("glass/expanders", &got);
    }

    /// A 59 px places tile in each state at scale `d`, over the bar's panel: the plain tile
    /// first.
    fn places_tiles(d: i32) -> Vec<Canvas> {
        tiles_in(&theme_for(Interface::Glass), d)
    }

    fn dark_glass() -> Theme {
        crate::interfaces::theme_with(
            Interface::Glass,
            crate::blue::Variant::default(),
            false,
            &crate::glass::Settings {
                mode: crate::glass::Mode::Dark,
                ..crate::glass::Settings::default()
            },
        )
    }

    fn tiles_in(theme: &Theme, d: i32) -> Vec<Canvas> {
        use crate::look::widgets::placesbar::{draw_panel, draw_tile};
        use crate::style::State;
        let theme = theme.scaled(d);
        let p = theme.paint();
        let r = Rect::new(0, 0, 87, 59).scaled(d);
        [
            None,
            Some(State::Hot),
            Some(State::Checked),
            Some(State::CheckedHot),
            Some(State::Pressed),
        ]
        .into_iter()
        .map(|state| {
            let mut c = Canvas::new(r.width as u32, r.height as u32);
            draw_panel(&mut c, &p, r);
            if let Some(state) = state {
                draw_tile(&mut c, &p, r, state);
            }
            c
        })
        .collect()
    }

    /// A places tile stands 1 px in from the bar's sides with its corners round: lit, selected
    /// and selected under the pointer in the list items' boxes, held in a grey box; at 2 its
    /// round corners are soft.
    #[test]
    fn glass_places_tiles_box_each_state() {
        for d in [1, 2] {
            let tiles = places_tiles(d);
            for i in 0..tiles.len() {
                for j in i + 1..tiles.len() {
                    assert_ne!(
                        tiles[i].pixels, tiles[j].pixels,
                        "states {i} and {j} at {d}"
                    );
                }
            }
            let panel = tiles[0].get(40 * d, 30 * d);
            for (t, outline, fill) in [
                (&tiles[1], 0xB6D1FB, 0xFAFBFD),
                (&tiles[2], 0x81A5DC, 0xEAF3FE),
                (&tiles[3], 0x7A9BCD, 0xDBE9FC),
                (&tiles[4], 0xA6A7A7, 0xCACBCB),
            ] {
                assert_eq!(t.get(40 * d, 0), rgb(outline), "the outline's top at {d}");
                assert_eq!(t.get(d, 30 * d), rgb(outline), "its left side at {d}");
                assert_eq!(
                    t.get(86 * d - 1, 30 * d),
                    rgb(outline),
                    "its right side at {d}"
                );
                assert_eq!(t.get(40 * d, 59 * d - 1), rgb(outline), "its foot at {d}");
                assert_eq!(t.get(d - 1, 30 * d), panel, "the bar beside it at {d}");
                assert_eq!(t.get(87 * d - 1, 30 * d), panel, "and on its right at {d}");
                assert_ne!(t.get(d, 0), rgb(outline), "a round corner at {d}");
                near("the fill's top", t.get(40 * d, 2 * d), fill, 3);
                if d == 2 {
                    let mixed = |p: u32| p != panel && p != rgb(outline);
                    assert!(
                        (0..3).any(|y| (2..5).any(|x| mixed(t.get(x, y)))),
                        "a soft corner at 2"
                    );
                }
            }
        }
    }

    /// The places tiles keep their pixels at scale 1 and 2.
    #[test]
    fn places_tiles_pin_at_scale_1_and_2() {
        let got: Vec<_> = [1, 2]
            .into_iter()
            .flat_map(|d| keyed(&TILE_STATES, d, places_tiles(d)))
            .collect();
        crate::pins::check("glass/places_tiles", &got);
    }

    /// In dark Glass the lit, selected and selected-and-lit tiles stand apart: each fill is
    /// lighter than the last and the selected ones bluer than the lit one.
    #[test]
    fn dark_glass_places_tiles_tell_their_states_apart() {
        let lum = |p: u32| [16, 8, 0].map(|sh| (p >> sh) & 0xFF).iter().sum::<u32>();
        let blue = |p: u32| (p & 0xFF) as i32 - ((p >> 16) & 0xFF) as i32;
        for d in [1, 2] {
            let tiles = tiles_in(&dark_glass(), d);
            let fill = |i: usize| tiles[i].get(40 * d, 30 * d);
            let (panel, lit, picked, both) = (fill(0), fill(1), fill(2), fill(3));
            assert!(
                lum(lit) > lum(panel) + 30,
                "lit {lit:08X} over the panel {panel:08X} at {d}"
            );
            assert!(
                blue(picked) > blue(lit) + 40,
                "selected {picked:08X} bluer than lit {lit:08X} at {d}"
            );
            assert!(
                lum(both) > lum(picked) + 40,
                "selected and lit {both:08X} lighter than selected {picked:08X} at {d}"
            );
            for i in 1..4 {
                assert_ne!(
                    tiles[i].get(40 * d, 0),
                    tiles[i % 3 + 1].get(40 * d, 0),
                    "outlines {i} at {d}"
                );
            }
        }
    }

    /// The dark places tiles keep their pixels at scale 1 and 2.
    #[test]
    fn dark_places_tiles_pin_at_scale_1_and_2() {
        let got: Vec<_> = [1, 2]
            .into_iter()
            .flat_map(|d| keyed(&TILE_STATES, d, tiles_in(&dark_glass(), d)))
            .collect();
        crate::pins::check("glass/places_tiles_dark", &got);
    }

    /// A 120x20 row's box in each list state at scale `d` over the theme's window colour: the
    /// bare row first.
    fn rows_in(theme: &Theme, d: i32) -> Vec<Canvas> {
        use crate::style::{Part, State};
        let st = theme.look.style().expect("a styled look");
        let r = Rect::new(0, 0, 120, 20).scaled(d);
        [
            None,
            Some(State::Hot),
            Some(State::Checked),
            Some(State::CheckedHot),
            Some(State::Inactive),
            Some(State::Focused),
        ]
        .into_iter()
        .map(|state| {
            let mut c = Canvas::new(r.width as u32, r.height as u32);
            c.fill_rect(r, theme.colors.window);
            if let Some(state) = state {
                st.draw(&mut c, r, Part::ListItem, state, d);
            }
            c
        })
        .collect()
    }

    /// In dark Glass a lit, a selected and a selected-and-lit row stand apart as the places
    /// tiles do: lit lighter than the list, selected bluer than lit, selected-and-lit lighter
    /// than selected.
    #[test]
    fn dark_glass_list_items_tell_their_states_apart() {
        let lum = |p: u32| [16, 8, 0].map(|sh| (p >> sh) & 0xFF).iter().sum::<u32>();
        let blue = |p: u32| (p & 0xFF) as i32 - ((p >> 16) & 0xFF) as i32;
        for d in [1, 2] {
            let rows = rows_in(&dark_glass(), d);
            let fill = |i: usize| rows[i].get(60 * d, 10 * d);
            let (list, lit, picked, both) = (fill(0), fill(1), fill(2), fill(3));
            assert!(
                lum(lit) > lum(list) + 30,
                "lit {lit:08X} over the list {list:08X} at {d}"
            );
            assert!(
                blue(picked) > blue(lit) + 40,
                "selected {picked:08X} bluer than lit {lit:08X} at {d}"
            );
            assert!(
                lum(both) > lum(picked) + 40,
                "selected and lit {both:08X} lighter than selected {picked:08X} at {d}"
            );
        }
    }

    /// A dark list's focus alone is a blue outline well lighter than the list, round the list's
    /// own face.
    #[test]
    fn a_dark_focus_outline_reads_on_the_list() {
        let lum = |p: u32| [16, 8, 0].map(|sh| (p >> sh) & 0xFF).iter().sum::<u32>();
        let blue = |p: u32| (p & 0xFF) as i32 - ((p >> 16) & 0xFF) as i32;
        for d in [1, 2] {
            let rows = rows_in(&dark_glass(), d);
            let list = rows[0].get(60 * d, 10 * d);
            let outline = rows[5].get(60 * d, 0);
            assert!(
                lum(outline) > lum(list) + 240,
                "outline {outline:08X} over the list {list:08X} at {d}"
            );
            assert!(blue(outline) > 80, "outline {outline:08X} is blue at {d}");
            let inside = rows[5].get(60 * d, 10 * d);
            assert!(
                lum(inside).abs_diff(lum(list)) <= 12,
                "inside {inside:08X} keeps the list {list:08X} at {d}"
            );
        }
    }

    /// A dark list's selection without the focus is a grey box lighter than the list and than
    /// a lit row, so the picked row stays easy to find once the focus leaves.
    #[test]
    fn a_dark_selection_without_the_focus_reads_above_a_lit_row() {
        let lum = |p: u32| [16, 8, 0].map(|sh| (p >> sh) & 0xFF).iter().sum::<u32>();
        for d in [1, 2] {
            let rows = rows_in(&dark_glass(), d);
            let fill = |i: usize| rows[i].get(60 * d, 10 * d);
            let (list, lit, dim) = (fill(0), fill(1), fill(4));
            assert!(
                lum(dim) > lum(list) + 60,
                "dimmed {dim:08X} over the list {list:08X} at {d}"
            );
            assert!(
                lum(dim) > lum(lit) + 30,
                "dimmed {dim:08X} over lit {lit:08X} at {d}"
            );
            let (r, b) = ((dim >> 16) & 0xFF, dim & 0xFF);
            assert!(b.abs_diff(r) <= 0x0C, "dimmed {dim:08X} is grey at {d}");
        }
    }

    /// The dark list rows keep their pixels at scale 1 and 2.
    #[test]
    fn dark_list_items_pin_at_scale_1_and_2() {
        let got: Vec<_> = [1, 2]
            .into_iter()
            .flat_map(|d| keyed(&ROW_STATES, d, rows_in(&dark_glass(), d)))
            .collect();
        crate::pins::check("glass/list_items_dark", &got);
    }

    /// Writes target/glass-dark-places-preview.png: the dark places tiles plain, lit,
    /// selected, selected and lit, held.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_glass_dark_places_preview() {
        let tiles = tiles_in(&dark_glass(), 2);
        let mut out = Canvas::new(5 * 180, 130);
        for (i, t) in tiles.iter().enumerate() {
            out.blit_over(i as i32 * 180, 0, t);
        }
        crate::raster::write_preview(&out, "glass-dark-places-preview.png");
    }

    /// Writes target/glass-items-preview.png: lists in each state, the
    /// tree with the pointer in it and over Documents' expander, and a
    /// selected desktop icon over black and over white.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_glass_items_preview() {
        let theme = theme_for(Interface::Glass);
        let mut out = Canvas::new(600, 340);
        out.fill_rect(out.bounds(), Color::rgb(0xEF, 0xEE, 0xEF));
        let (a, _, _) = list(&theme, |lv| {
            lv.selection.set.extend([0, 2, 3]);
            lv.selection.focus = Some(3);
            lv.hot = Some(1);
        });
        out.blit_over(0, 0, &a);
        let (b, _, _) = list(&theme, |lv| {
            lv.selection.set.insert(0);
            lv.selection.focus = Some(2);
            lv.focus_ring = true;
            lv.inactive = true;
            lv.hot = Some(4);
        });
        out.blit_over(290, 0, &b);
        let text = text();
        let (t, _) = tree(&theme, |tv, lay| {
            tv.track(lay, 20, 10 + 17 + 8);
        });
        out.blit_over(0, 175, &t);
        for (i, bg) in [0x000000u32, 0xFFFFFF].iter().enumerate() {
            let mut d = Canvas::new(90, 90);
            d.fill_rect(
                d.bounds(),
                Color::rgb((bg >> 16) as u8, (bg >> 8) as u8, *bg as u8),
            );
            let pick = CellMark::selected(false, (0, 0));
            iconview::draw_cell_at(
                &mut d,
                (5, 5),
                iconview::Cell::square(iconview::CELL),
                &theme,
                &text,
                "Computer",
                None,
                false,
                pick,
                None,
                iconview::Ground::Wallpaper,
            );
            out.blit_over(220 + i as i32 * 100, 200, &d);
        }
        crate::raster::write_preview(&out, "glass-items-preview.png");
    }
}
