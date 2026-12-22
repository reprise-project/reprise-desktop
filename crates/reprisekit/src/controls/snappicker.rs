//! The snap layouts panel's model (the lit tile, by the pointer or the
//! keys), its access part, and Classic's and Blue's painter: the look's
//! flyout frame with flat tiles. The geometry is the root
//! [`crate::snaplayouts`], re-exported here.

pub use crate::snaplayouts::*;

use crate::access::accesskit::{NodeId, Role};
use crate::access::{self, Tree};
use crate::flyout;
use crate::raster::{Canvas, Rect};
use crate::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Enter,
    Escape,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    Pick(Zone),
    Close,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapPicker {
    pub hot: Option<Zone>,
}

impl SnapPicker {
    /// The pointer is on free tile `zone` (None: off every free tile).
    /// Leaving the tiles keeps the lit one, so the keys go on from it.
    pub fn hover(&mut self, zone: Option<Zone>) -> Event {
        match zone {
            Some(z) if self.hot != Some(z) => {
                self.hot = Some(z);
                Event::Redraw
            }
            _ => Event::None,
        }
    }

    pub fn click(&self, zone: Option<Zone>) -> Event {
        zone.map_or(Event::None, Event::Pick)
    }

    /// Right and Left step through the free tiles in reading order, round
    /// from the last to the first; Down and Up go to the cell below or
    /// above ([`vertical`]). With nothing lit, any arrow lights the first
    /// free tile. Enter picks the lit tile, Escape closes.
    pub fn key(&mut self, layout: &PickerLayout, key: Key) -> Event {
        let order = layout.order();
        if order.is_empty() {
            return if key == Key::Escape {
                Event::Close
            } else {
                Event::None
            };
        }
        let next = match (key, self.hot) {
            (Key::Escape, _) => return Event::Close,
            (Key::Enter, hot) => return hot.map_or(Event::None, Event::Pick),
            (_, None) => order[0],
            (Key::Right | Key::Left, Some(h)) => {
                let i = order.iter().position(|&z| z == h).unwrap_or(0);
                let step = if key == Key::Right {
                    1
                } else {
                    order.len() - 1
                };
                order[(i + step) % order.len()]
            }
            (Key::Down | Key::Up, Some(h)) => match vertical(layout, &order, h, key == Key::Down) {
                Some(z) => z,
                None => return Event::None,
            },
        };
        self.hot = Some(next);
        Event::Redraw
    }
}

/// The free tile Down (`down`) or Up goes to from lit tile `hot`: in the
/// nearest row of cells below (above) that has one, round to the top
/// (bottom) row past the last; there the cell nearest `hot`'s centre
/// across, and in it the tile nearest across, then the one on the side
/// it is entered from. None with no other row.
fn vertical(layout: &PickerLayout, order: &[Zone], hot: Zone, down: bool) -> Option<Zone> {
    let row = layout.cells.get(hot.0)?.y;
    let at = *layout.tiles.get(hot.0)?.get(hot.1)?;
    let x = at.x + at.width / 2;
    let across = |v0: i32, v1: i32| (v0 - x).max(x - v1).max(0);
    (order.iter().copied())
        .filter(|&(l, _)| layout.cells[l].y != row)
        .min_by_key(|&(l, z)| {
            let (c, t) = (layout.cells[l], layout.tiles[l][z]);
            let ahead = (c.y > row) == down;
            let rank = if down { c.y } else { -c.y };
            let side = if down { t.y } else { -t.bottom() };
            let mid = t.x + t.width / 2;
            (!ahead, rank, across(c.x, c.right()), (mid - x).abs(), side)
        })
}

/// Classic's and Blue's panel, `layout` in device pixels at
/// `theme.scale`: the look's flyout frame in the face colour, each tile
/// flat in the face colour inside a 1 px [`line`](crate::schemes::line)
/// edge, the lit one `hilight`; a filled tile `button_shadow` with its
/// window's icon (`icons`) centred, its edge `hilight` while its cell
/// holds the lit tile. A High Contrast scheme's lit tile keeps the line,
/// and its filled one is `gray_text`.
pub fn draw(
    theme: &Theme,
    layout: &PickerLayout,
    icons: &[(Zone, &Canvas)],
    hot: Option<Zone>,
) -> Canvas {
    let cs = &theme.colors;
    let s = layout.scale.max(1);
    let mut c = Canvas::new(layout.width.max(1) as u32, layout.height.max(1) as u32);
    let all = Rect::new(0, 0, layout.width, layout.height);
    flyout::draw_panel(theme, &mut c, all, cs.button_face, flyout::Backdrop::None);
    let line = crate::schemes::line(cs);
    let (taken, lit_line) = match crate::schemes::is_high_contrast(cs) {
        true => (cs.gray_text, line),
        false => (cs.button_shadow, cs.hilight),
    };
    for (l, tiles) in layout.tiles.iter().enumerate() {
        let lit_cell = layout.cell_lit(hot, l);
        for (z, r) in tiles.iter().enumerate() {
            let filled = layout.filled[l][z];
            let (edge, fill) = if hot == Some((l, z)) {
                (lit_line, cs.hilight)
            } else if filled {
                (if lit_cell { cs.hilight } else { line }, taken)
            } else {
                (line, cs.button_face)
            };
            c.fill_rect(*r, edge);
            c.fill_rect(r.inset(s), fill);
            if let Some((_, icon)) = icons.iter().find(|(k, _)| *k == (l, z)) {
                let (w, h) = (icon.width as i32, icon.height as i32);
                let at = (r.x + (r.width - w) / 2, r.y + (r.height - h) / 2);
                let ink = match hot == Some((l, z)) {
                    true => cs.hilight_text,
                    false => cs.button_text,
                };
                let icon = crate::icon::on_canvas(icon, &c, at, ink, s);
                c.blit_over(at.0, at.1, &icon);
            }
        }
    }
    c
}

/// The panel's access part, from its top-left: a group per cell, "Layout
/// 2 of 9" ("..., suggestion" for a suggestion), holding a button per
/// zone, "Zone 1 of 3" ("..., Notepad" for a filled zone, which takes no
/// focus). Returns the lit tile's node, else `parent`.
pub fn access(
    layout: &PickerLayout,
    specs: &[CellSpec],
    hot: Option<Zone>,
    tree: &mut Tree,
    parent: NodeId,
) -> NodeId {
    let n = layout.cells.len();
    let mut focus = parent;
    for (l, (cell, tiles)) in layout.cells.iter().zip(&layout.tiles).enumerate() {
        let name = if layout.suggestion[l] {
            tr!(
                "snappicker-layout-suggestion",
                index = (l + 1) as i64,
                count = n as i64
            )
        } else {
            tr!(
                "snappicker-layout",
                index = (l + 1) as i64,
                count = n as i64
            )
        };
        let group = tree.push(parent, l, access::named(Role::Group, *cell, &name));
        for (z, r) in tiles.iter().enumerate() {
            let title = (specs.get(l))
                .and_then(|s| s.filled.iter().find(|f| f.0 == z))
                .map(|f| f.1.as_str());
            let label = match title {
                Some(t) => tr!(
                    "snappicker-zone-titled",
                    index = (z + 1) as i64,
                    count = tiles.len() as i64,
                    title = t
                ),
                None => tr!(
                    "snappicker-zone",
                    index = (z + 1) as i64,
                    count = tiles.len() as i64
                ),
            };
            let mut node = access::titled(Role::Button, *r, &label);
            access::focusable(&mut node, title.is_none());
            let id = tree.push(group, z, node);
            if hot == Some((l, z)) {
                focus = id;
            }
        }
    }
    focus
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::theme::Color;

    const WORK: (i32, i32) = (1920, 1050);

    fn icon() -> Canvas {
        let mut c = Canvas::new(16, 16);
        c.fill_rect(c.bounds(), Color::rgb(0x31, 0x6A, 0xC5));
        c
    }

    #[test]
    fn the_arrows_walk_the_free_zones_and_enter_picks() {
        let l = PickerLayout::compute(Shape::Grid, WORK, &sample_cells());
        let mut p = SnapPicker::default();
        assert_eq!(p.key(&l, Key::Enter), Event::None, "nothing lit");
        assert_eq!(p.key(&l, Key::Right), Event::Redraw);
        assert_eq!(p.hot, Some((0, 1)), "the suggestion's free half first");
        p.key(&l, Key::Right);
        assert_eq!(p.hot, Some((1, 0)));
        p.key(&l, Key::Left);
        p.key(&l, Key::Left);
        assert_eq!(p.hot, Some((6, 2)), "round to the last zone");
        p.key(&l, Key::Down);
        assert_eq!(p.hot, Some((0, 1)), "round to the top row's free zone");
        p.key(&l, Key::Up);
        assert_eq!(p.hot, Some((6, 2)), "round to the bottom row");
        assert_eq!(p.key(&l, Key::Enter), Event::Pick((6, 2)));
        assert_eq!(p.key(&l, Key::Escape), Event::Close);
    }

    #[test]
    fn up_and_down_go_to_the_cell_above_or_below_and_its_tile_nearest_across() {
        let l = PickerLayout::compute(Shape::Grid, WORK, &sample_cells());
        let mut p = SnapPicker { hot: Some((1, 0)) };
        let mut walk = |key, to: Zone, why: &str| {
            assert_eq!(p.key(&l, key), Event::Redraw, "{why}");
            assert_eq!(p.hot, Some(to), "{why}");
        };
        walk(Key::Down, (4, 0), "the tall left zone below the left half");
        walk(
            Key::Down,
            (6, 2),
            "the last row's one cell, its column nearest across",
        );
        walk(Key::Down, (0, 1), "round to the top row's free zone");
        walk(Key::Right, (1, 0), "Right steps along the row");
        walk(Key::Right, (1, 1), "into the right half");
        walk(
            Key::Down,
            (4, 1),
            "the top right quarter below the right half",
        );
        walk(Key::Up, (1, 1), "back up to the right half");
        walk(Key::Right, (2, 0), "on to the next cell in the row");
        walk(Key::Right, (2, 1), "its narrow right zone");
        walk(Key::Down, (5, 2), "the top right quarter below it");
        walk(
            Key::Down,
            (6, 2),
            "the last row's one cell, its right column",
        );
        walk(
            Key::Up,
            (3, 2),
            "the cell above in its own column, its right third",
        );
        walk(Key::Up, (0, 1), "the free half above that");
        walk(Key::Up, (6, 2), "round to the bottom row");
    }

    #[test]
    fn up_and_down_in_a_single_row_change_nothing() {
        let l = PickerLayout::compute(Shape::Row, WORK, &sample_cells()[..3]);
        let mut p = SnapPicker { hot: Some((1, 0)) };
        assert_eq!(p.key(&l, Key::Down), Event::None);
        assert_eq!(p.key(&l, Key::Up), Event::None);
        assert_eq!(p.hot, Some((1, 0)));
    }

    #[test]
    fn the_pointer_lights_a_zone_and_a_click_picks_it() {
        let mut p = SnapPicker::default();
        assert_eq!(p.hover(Some((1, 1))), Event::Redraw);
        assert_eq!(p.hover(Some((1, 1))), Event::None);
        assert_eq!(p.hover(None), Event::None);
        assert_eq!(p.hot, Some((1, 1)), "kept for the keys");
        assert_eq!(p.click(Some((0, 1))), Event::Pick((0, 1)));
        assert_eq!(p.click(None), Event::None);
    }

    /// Classic: a raised panel, flat tiles in the face colour with a 1 px
    /// shadow edge, the lit tile `hilight`, a filled tile `button_shadow`
    /// with the window's icon and, beside the lit tile, a `hilight` edge.
    #[test]
    fn classic_draws_flat_tiles_on_its_raised_panel() {
        let t = Theme::default();
        let cs = &t.colors;
        let l = PickerLayout::compute(Shape::Grid, WORK, &sample_cells());
        let i = icon();
        let c = draw(&t, &l, &[((0, 0), &i)], Some((0, 1)));
        assert_eq!((c.width as i32, c.height as i32), (344, 242));
        assert_eq!(c.get(1, 1), cs.button_hilight.argb(), "the raised edge");
        let free = l.tiles[1][0];
        assert_eq!(
            c.get(free.x, free.y),
            cs.button_shadow.argb(),
            "the tile's edge"
        );
        assert_eq!(c.get(free.x + 5, free.y + 5), cs.button_face.argb());
        let lit = l.tiles[0][1];
        assert_eq!(c.get(lit.x, lit.y), cs.hilight.argb());
        assert_eq!(c.get(lit.x + 5, lit.y + 5), cs.hilight.argb());
        let filled = l.tiles[0][0];
        assert_eq!(
            c.get(filled.x, filled.y),
            cs.hilight.argb(),
            "lit beside the hot tile"
        );
        assert_eq!(c.get(filled.x + 2, filled.y + 2), cs.button_shadow.argb());
        let mid = (filled.x + filled.width / 2, filled.y + filled.height / 2);
        assert_eq!(c.get(mid.0, mid.1), i.get(8, 8), "the icon in the middle");
    }

    #[test]
    fn every_zone_has_a_line_in_the_text_colour_under_high_contrast() {
        let i = icon();
        let l = PickerLayout::compute(Shape::Grid, WORK, &sample_cells());
        for contrast in crate::glass::contrast::Contrast::ALL {
            let t = Theme {
                colors: contrast.colors(),
                ..Theme::default()
            };
            let cs = &t.colors;
            let c = draw(&t, &l, &[((0, 0), &i)], Some((1, 0)));
            for (z, r) in l.tiles.iter().flatten().enumerate() {
                assert_eq!(c.get(r.x, r.y), cs.button_text.argb(), "{contrast:?} {z}");
            }
            let fill = |r: Rect| c.get(r.x + 2, r.y + 2);
            assert_eq!(
                fill(l.tiles[0][0]),
                cs.gray_text.argb(),
                "{contrast:?}: taken"
            );
            assert_eq!(fill(l.tiles[1][0]), cs.hilight.argb(), "{contrast:?}: lit");
            assert_eq!(
                fill(l.tiles[2][0]),
                cs.button_face.argb(),
                "{contrast:?}: free"
            );
        }
    }

    #[test]
    fn classic_doubles_at_scale_2() {
        let t1 = Theme::default();
        let t2 = t1.scaled(2);
        let l = PickerLayout::compute(Shape::Grid, WORK, &sample_cells());
        let a = draw(&t1, &l, &[], Some((5, 2)));
        let b = draw(&t2, &l.scaled(2), &[], Some((5, 2)));
        for y in 0..l.height {
            for x in 0..l.width {
                assert_eq!(b.get(2 * x + 1, 2 * y + 1), a.get(x, y), "({x}, {y})");
            }
        }
    }

    #[test]
    fn blue_draws_flat_tiles_in_its_colours() {
        let t = theme_for(Interface::Blue);
        let cs = &t.colors;
        let l = PickerLayout::compute(Shape::Grid, WORK, &sample_cells());
        let c = draw(&t, &l, &[], Some((2, 1)));
        let lit = l.tiles[2][1];
        assert_eq!(c.get(lit.x + 3, lit.y + 3), cs.hilight.argb());
        assert_eq!(
            cs.hilight,
            crate::blue::Variant::Blue.scheme().system.hilight
        );
        let free = l.tiles[3][0];
        assert_eq!(c.get(free.x + 3, free.y + 3), cs.button_face.argb());
    }

    #[test]
    fn the_bar_row_draws_every_cell_in_one_row() {
        let t = Theme::default();
        let l = PickerLayout::compute(Shape::Row, WORK, &sample_cells());
        let c = draw(&t, &l, &[], Some((6, 2)));
        assert_eq!(
            (c.width as i32, c.height as i32),
            (13 * 2 + 7 * 98 + 6 * 12, 90)
        );
        let lit = l.tiles[6][2];
        assert_eq!(c.get(lit.x + 3, lit.y + 3), t.colors.hilight.argb());
    }

    #[test]
    fn access_counts_layouts_and_names_filled_zones() {
        let l = PickerLayout::compute(Shape::Grid, WORK, &sample_cells());
        let mut tree = Tree::window("Snap layouts", (l.width, l.height));
        let focus = access(&l, &sample_cells(), Some((5, 3)), &mut tree, access::ROOT);
        assert!(
            tree.find(Role::Group, "Layout 1 of 7, suggestion")
                .is_some()
        );
        assert!(tree.find(Role::Group, "Layout 6 of 7").is_some());
        assert!(tree.find(Role::Button, "Zone 1 of 2, Notepad").is_some());
        assert_eq!(tree.get(focus).unwrap().label(), Some("Zone 4 of 4"));
    }

    /// A one-grey window icon on a filled tile of a dark scheme takes the button text, at scale 1
    /// and 2.
    #[test]
    fn a_dark_symbolic_icon_takes_the_button_text_on_a_dark_tile() {
        use crate::icon::testing::{dark_glyph_hash, dark_themes};
        let mut got = Vec::new();
        for (name, theme) in dark_themes() {
            if theme.look.style().is_some_and(|s| s.glass.is_some()) {
                continue;
            }
            for s in [1, 2] {
                let l = PickerLayout::compute(Shape::Grid, WORK, &sample_cells()).scaled(s);
                assert!(l.filled[0][0], "the suggestion's left half holds a window");
                let drawn = |icon: Canvas| draw(&theme, &l, &[((0, 0), &icon)], None);
                let hash = dark_glyph_hash(&format!("{name} @{s}"), ICON_PX * s, 1, drawn);
                got.push((format!("{name} {s}"), hash));
            }
        }
        crate::pins::check("controls/snappicker_dark_icon", &got);
    }

    /// A one-grey window icon on the lit tile takes the selection's text, in High Contrast White
    /// and Classic's Standard scheme, at scale 1 and 2.
    #[test]
    fn a_dark_symbolic_icon_on_the_lit_tile_takes_the_selection_text() {
        use crate::icon::testing::dark_glyph_hash;
        let hc_white = Theme {
            colors: crate::schemes::scheme("High Contrast White").unwrap(),
            ..Theme::default()
        };
        let mut got = Vec::new();
        for (name, theme) in [("hc white", hc_white), ("standard", Theme::default())] {
            for s in [1, 2] {
                let l = PickerLayout::compute(Shape::Grid, WORK, &sample_cells()).scaled(s);
                let drawn = |icon: Canvas| draw(&theme, &l, &[((0, 0), &icon)], Some((0, 0)));
                let hash = dark_glyph_hash(&format!("{name} @{s}"), ICON_PX * s, 1, drawn);
                got.push((format!("{name} {s}"), hash));
            }
        }
        crate::pins::check("controls/snappicker_hot_icon", &got);
    }
}
