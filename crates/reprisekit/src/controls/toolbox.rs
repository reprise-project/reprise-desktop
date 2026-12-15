//! A raster editor's tool box: square toggle buttons in two columns, the current one latched
//! down, over a sunken well of the current tool's options. Layout is logical and grows by the
//! box's whole-step `unit`, bevels and frames kept; `draw` scales by `s`.

use crate::access::{self, Tree, accesskit};
use crate::gridstep::Step;
use crate::look::Paint;
use crate::look::widgets::{draw_field_frame, draw_focus_ring, toolbar as look};
use crate::raster::{Canvas, Rect};
use crate::theme::Color;
use accesskit::{NodeId, Role, Toggled};

const WIDTH: i32 = 56;
pub const CELL: i32 = 25;
const COLS: i32 = 2;
const PAD: i32 = 3;
const WELL_GAP: i32 = 4;
pub const WELL_H: i32 = 66;
/// The well's sunken frame, which the option cells sit inside.
const WELL_EDGE: i32 = 2;
/// The focus mark's inset from a tool button's edge.
const FOCUS_INSET: i32 = 3;

/// A tool button. `glyph` is a coverage mask drawn at the paint scale times the box's `unit`
/// (16x16 logical); only its alpha is read.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    pub glyph: Option<Canvas>,
}

/// One cell of the options well, a coverage mask like [`Tool::glyph`].
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub name: String,
    pub glyph: Option<Canvas>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolBox {
    pub tools: Vec<Tool>,
    pub current: usize,
    pub hot: Option<usize>,
    pub pressed: Option<usize>,
    /// The tool the keyboard is on, drawn with a focus mark.
    pub focus: Option<usize>,
    pub options: Vec<Choice>,
    pub option_cols: usize,
    pub option: Option<usize>,
    /// The whole multiple of its 100% size the box is laid out at, the text's
    /// [`crate::theme::TextUnits::small`].
    pub unit: i32,
}

impl ToolBox {
    fn unit(&self) -> i32 {
        self.unit.max(1)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub bounds: Rect,
    pub tools: Vec<Rect>,
    pub well: Rect,
    pub options: Vec<Rect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Tool(usize),
    Option(usize),
}

fn tool_rows(tb: &ToolBox) -> i32 {
    rows_of(tb.tools.len())
}

fn rows_of(tools: usize) -> i32 {
    (tools as i32 + COLS - 1) / COLS
}

/// The width a host reserves for a box laid out at `unit`.
pub fn width(unit: i32) -> i32 {
    WIDTH * unit.max(1)
}

/// The height the box needs: its buttons and the options well.
pub fn height(tb: &ToolBox) -> i32 {
    height_of(tb.tools.len(), tb.unit())
}

/// [`height`] of a box of `tools` buttons laid out at `unit`.
pub fn height_of(tools: usize, unit: i32) -> i32 {
    (PAD + rows_of(tools) * CELL + WELL_GAP + WELL_H + PAD) * unit.max(1)
}

/// The buttons centred across `r` from its top, the well under them and its option cells.
pub fn layout(tb: &ToolBox, r: Rect) -> Layout {
    let k = tb.unit();
    let cell = CELL * k;
    let x0 = r.x + (r.width - COLS * cell) / 2;
    let y0 = r.y + PAD * k;
    let tools = (0..tb.tools.len() as i32)
        .map(|i| Rect::new(x0 + i % COLS * cell, y0 + i / COLS * cell, cell, cell))
        .collect();
    let well = Rect::new(
        x0,
        y0 + tool_rows(tb) * cell + WELL_GAP * k,
        COLS * cell,
        WELL_H * k,
    );
    let inner = well.inset(WELL_EDGE);
    let cols = tb.option_cols.max(1) as i32;
    let rows = (tb.options.len() as i32 + cols - 1) / cols;
    let (cw, ch) = (inner.width / cols, inner.height / rows.max(1));
    let ox = inner.x + (inner.width - cw * cols) / 2;
    let options = (0..tb.options.len() as i32)
        .map(|i| Rect::new(ox + i % cols * cw, inner.y + i / cols * ch, cw, ch))
        .collect();
    Layout {
        bounds: r,
        tools,
        well,
        options,
    }
}

/// Tool `at` of `tools` moved by an arrow, Home or End over the box's rows.
pub fn step(tools: usize, at: usize, step: Step) -> usize {
    step.from(at, tools, COLS as usize)
}

pub fn hit(lay: &Layout, x: i32, y: i32) -> Option<Hit> {
    let find = |rects: &[Rect]| rects.iter().position(|r| r.contains(x, y));
    find(&lay.tools)
        .map(Hit::Tool)
        .or_else(|| find(&lay.options).map(Hit::Option))
}

/// `glyph`'s coverage in `ink`, centred in device rect `r` and moved `off` right and down.
fn draw_glyph(c: &mut Canvas, r: Rect, glyph: Option<&Canvas>, ink: Color, off: i32) {
    let Some(g) = glyph else {
        return;
    };
    let (w, h) = g.device_size();
    let x = r.x + (r.width - w as i32) / 2 + off;
    let y = r.y + (r.height - h as i32) / 2 + off;
    c.blit_alpha(x, y, g, ink);
}

pub fn draw(c: &mut Canvas, p: &Paint, tb: &ToolBox, lay: &Layout) {
    let (cs, s) = (p.cs, p.s);
    p.fill_back(c, lay.bounds.scaled(s));
    for (i, (tool, r)) in tb.tools.iter().zip(&lay.tools).enumerate() {
        let state = look::state(
            true,
            tb.hot == Some(i),
            tb.pressed == Some(i),
            tb.current == i,
        );
        let sr = r.scaled(s);
        look::draw_button(c, p, sr, None, state);
        let off = look::content_shift(p, state);
        draw_glyph(c, sr, tool.glyph.as_ref(), cs.button_text, off);
        if tb.focus == Some(i) {
            draw_focus_ring(c, p, sr.inset(FOCUS_INSET * s), cs.button_text);
        }
    }
    let well = lay.well.scaled(s);
    c.fill_rect(well, cs.button_face);
    draw_field_frame(c, p, well, cs.button_face);
    for (i, (choice, r)) in tb.options.iter().zip(&lay.options).enumerate() {
        let sr = r.scaled(s);
        let ink = if tb.option == Some(i) {
            c.fill_rect(sr, cs.hilight);
            cs.hilight_text
        } else {
            cs.button_text
        };
        draw_glyph(c, sr, choice.glyph.as_ref(), ink, 0);
    }
}

/// A toolbar of toggle buttons named by their tools, the current one pressed, and a radio group
/// of the options. Returns the node the keyboard is on: the focused tool's, else the toolbar's.
pub fn access(tb: &ToolBox, lay: &Layout, tree: &mut Tree, parent: NodeId) -> NodeId {
    let bar = tree.push(
        parent,
        "toolbox",
        access::named(Role::Toolbar, lay.bounds, &tr!("toolbox-tools")),
    );
    let mut focus = bar;
    for (i, (tool, &r)) in tb.tools.iter().zip(&lay.tools).enumerate() {
        let n = access::toggle(
            Role::Button,
            r,
            &tool.name,
            Toggled::from(tb.current == i),
            true,
        );
        let id = tree.push(bar, ("tool", i), n);
        if tb.focus == Some(i) {
            focus = id;
        }
    }
    let group = tree.push(bar, "options", access::node(Role::RadioGroup, lay.well));
    for (i, (choice, &r)) in tb.options.iter().zip(&lay.options).enumerate() {
        let n = access::toggle(
            Role::RadioButton,
            r,
            &choice.name,
            Toggled::from(tb.option == Some(i)),
            true,
        );
        tree.push(group, ("option", i), n);
    }
    focus
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::theme::Theme;

    use crate::pins::fnv;

    fn square(s: i32, inset: i32) -> Canvas {
        let mut g = Canvas::with_scale(16, 16, s);
        g.fill_rect(
            Rect::new(inset, inset, 16 - 2 * inset, 16 - 2 * inset),
            Color::rgb(0xFF, 0xFF, 0xFF),
        );
        g
    }

    fn sample(s: i32) -> ToolBox {
        ToolBox {
            tools: (0..6)
                .map(|i| Tool {
                    name: format!("Tool {i}"),
                    glyph: Some(square(s, 4)),
                })
                .collect(),
            current: 0,
            hot: None,
            pressed: None,
            focus: None,
            options: (0..3)
                .map(|i| Choice {
                    name: format!("Size {i}"),
                    glyph: Some(square(s, 6 - i)),
                })
                .collect(),
            option_cols: 1,
            option: Some(1),
            unit: 1,
        }
    }

    /// [`sample`] laid out at `unit`, its glyphs drawn to match.
    fn sample_at(s: i32, unit: i32) -> ToolBox {
        ToolBox {
            unit,
            ..sample(s * unit)
        }
    }

    fn themes() -> [(&'static str, Theme); 4] {
        let dark = crate::glass::Settings {
            mode: crate::glass::Mode::Dark,
            ..Default::default()
        };
        [
            ("classic", Theme::default()),
            ("blue", theme_for(Interface::Blue)),
            ("glass", theme_for(Interface::Glass)),
            (
                "glass dark",
                crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &dark),
            ),
        ]
    }

    fn drawn(theme: &Theme, tb: &ToolBox) -> (Canvas, Layout) {
        let s = theme.scale.max(1);
        let r = Rect::new(0, 0, width(tb.unit), height(tb));
        let lay = layout(tb, r);
        let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
        draw(&mut c, &theme.paint(), tb, &lay);
        (c, lay)
    }

    fn cell(c: &Canvas, r: Rect) -> Vec<u32> {
        (r.y..r.bottom())
            .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
            .map(|(x, y)| c.get(x, y))
            .collect()
    }

    #[test]
    fn each_state_is_pinned_in_every_look_at_scale_1_and_2() {
        let mut got = Vec::new();
        for (name, theme) in themes() {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let rest = sample(s);
                let states = [
                    ("rest", rest.clone()),
                    (
                        "hot",
                        ToolBox {
                            hot: Some(3),
                            ..rest.clone()
                        },
                    ),
                    (
                        "pressed",
                        ToolBox {
                            hot: Some(3),
                            pressed: Some(3),
                            ..rest.clone()
                        },
                    ),
                    (
                        "current hot",
                        ToolBox {
                            hot: Some(0),
                            ..rest.clone()
                        },
                    ),
                    (
                        "no options",
                        ToolBox {
                            current: 5,
                            options: vec![],
                            option: None,
                            ..rest.clone()
                        },
                    ),
                    ("unit 2", sample_at(s, 2)),
                    (
                        "focus",
                        ToolBox {
                            focus: Some(3),
                            ..rest.clone()
                        },
                    ),
                    (
                        "current focus",
                        ToolBox {
                            focus: Some(0),
                            ..rest.clone()
                        },
                    ),
                ];
                for (state, tb) in states {
                    got.push((format!("{name} {s} {state}"), fnv(&drawn(&theme, &tb).0)));
                }
            }
        }
        crate::pins::check("controls/toolbox", &got);
    }

    #[test]
    fn the_current_tool_is_latched_and_the_others_alike() {
        for (name, theme) in themes() {
            let (c, lay) = drawn(&theme, &sample(1));
            let (current, other) = (cell(&c, lay.tools[0]), cell(&c, lay.tools[2]));
            assert_ne!(current, other, "{name}: the current tool is drawn down");
            assert_eq!(
                other,
                cell(&c, lay.tools[4]),
                "{name}: tools at rest look alike"
            );
        }
    }

    #[test]
    fn the_focus_mark_is_drawn_on_the_focused_tool_alone() {
        for (name, theme) in themes() {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let rest = sample(s);
                let (plain, lay) = drawn(&theme, &rest);
                for i in [0, 3] {
                    let (c, _) = drawn(
                        &theme,
                        &ToolBox {
                            focus: Some(i),
                            ..rest.clone()
                        },
                    );
                    for (k, r) in lay.tools.iter().enumerate() {
                        let r = r.scaled(s);
                        let same = cell(&c, r) == cell(&plain, r);
                        assert_eq!(same, k != i, "{name} {s}: focus on {i}, tool {k}");
                    }
                    let ring = lay.tools[i].scaled(s).inset(FOCUS_INSET * s);
                    assert_eq!(
                        c.get(ring.x, ring.y),
                        theme.colors.button_text.argb(),
                        "{name} {s}: the mark's first dot"
                    );
                }
            }
        }
    }

    #[test]
    fn arrows_walk_the_two_columns_and_stop_at_the_ends() {
        assert_eq!(step(6, 0, Step::Right), 1);
        assert_eq!(step(6, 1, Step::Down), 3);
        assert_eq!(step(6, 4, Step::Down), 4);
        assert_eq!(step(6, 5, Step::Up), 3);
        assert_eq!(step(6, 5, Step::Right), 5);
        assert_eq!(step(6, 2, Step::Last), 5);
    }

    #[test]
    fn glass_draws_hot_and_pressed_tools_as_rounded_boxes_over_a_bare_face() {
        for (name, theme) in themes().into_iter().filter(|(n, _)| n.starts_with("glass")) {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let hot = ToolBox {
                    hot: Some(3),
                    ..sample(s)
                };
                let pressed = ToolBox {
                    pressed: Some(5),
                    ..hot.clone()
                };
                let (c, lay) = drawn(&theme, &pressed);
                let face = c.get(0, 0);
                let rest = lay.tools[2].scaled(s);
                let (x, y) = (rest.x + rest.width / 2, rest.y + s);
                assert_eq!(c.get(x, y), face, "{name} {s}: a tool at rest has no box");
                let off = |p: u32| -> i32 {
                    (0..3)
                        .map(|k| ((p >> (8 * k)) & 0xFF) as i32 - ((face >> (8 * k)) & 0xFF) as i32)
                        .map(i32::abs)
                        .sum()
                };
                for i in [3, 5] {
                    let r = lay.tools[i].scaled(s);
                    let (corner, edge) = (c.get(r.x, r.y), c.get(r.x + r.width / 2, r.y));
                    assert_ne!(edge, face, "{name} {s}: tool {i}'s box has a top edge");
                    assert!(
                        off(corner) < off(edge),
                        "{name} {s}: tool {i}'s corner is rounded off"
                    );
                }
                let (h, p) = (lay.tools[3].scaled(s), lay.tools[5].scaled(s));
                assert_ne!(cell(&c, h), cell(&c, p), "{name} {s}: held is not hot");
            }
        }
    }

    #[test]
    fn glyphs_take_the_ink_and_the_picked_option_is_highlighted() {
        for (name, theme) in themes() {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let cs = &theme.colors;
                let (c, lay) = drawn(&theme, &sample(s));
                let mid = |r: Rect| (r.x + r.width / 2, r.y + r.height / 2);
                let (x, y) = mid(lay.tools[2].scaled(s));
                assert_eq!(
                    c.get(x, y),
                    cs.button_text.argb(),
                    "{name} {s}: a tool's glyph"
                );
                let picked = lay.options[1].scaled(s);
                assert_eq!(
                    c.get(picked.x, picked.y),
                    cs.hilight.argb(),
                    "{name} {s}: the picked option's cell"
                );
                let (x, y) = mid(picked);
                assert_eq!(
                    c.get(x, y),
                    cs.hilight_text.argb(),
                    "{name} {s}: the picked option's glyph"
                );
                let first = lay.options[0].scaled(s);
                let (x, y) = mid(first);
                assert_eq!(
                    c.get(x, y),
                    cs.button_text.argb(),
                    "{name} {s}: another option's glyph"
                );
                assert_ne!(
                    c.get(first.x, first.y),
                    cs.hilight.argb(),
                    "{name} {s}: another option's cell"
                );
            }
        }
    }

    #[test]
    fn at_unit_2_buttons_well_and_options_double_and_glyphs_stay_centred() {
        let (one, two) = (sample(1), sample_at(1, 2));
        assert_eq!(width(2), 2 * width(1));
        assert_eq!(height(&two), 2 * height(&one));
        let at = |tb: &ToolBox, k: i32| layout(tb, Rect::new(10 * k, 20 * k, width(k), height(tb)));
        let (l1, l2) = (at(&one, 1), at(&two, 2));
        let doubled = |r: &Rect| r.scaled(2);
        assert_eq!(l2.tools, l1.tools.iter().map(doubled).collect::<Vec<_>>());
        assert_eq!(l2.well, l1.well.scaled(2));
        for (o1, o2) in l1.options.iter().zip(&l2.options) {
            assert!(
                o2.height >= 2 * o1.height && o2.width >= 2 * o1.width,
                "{o2:?}"
            );
            assert_eq!(
                l2.well.inset(WELL_EDGE).intersect(o2),
                *o2,
                "inside the well's frame"
            );
        }
        for (name, theme) in themes() {
            let cs = &theme.colors;
            let (c, lay) = drawn(&theme, &two);
            let r = lay.tools[2];
            let ink = |x: i32, y: i32| c.get(x, y) == cs.button_text.argb();
            assert!(
                ink(r.x + 17, r.y + 17),
                "{name}: the 32 px glyph's square starts"
            );
            assert!(ink(r.x + 32, r.y + 32), "{name}: and ends");
            assert!(
                !ink(r.x + 16, r.y + 16),
                "{name}: centred in the 50 px button"
            );
            assert!(!ink(r.x + 33, r.y + 33), "{name}: on both sides");
        }
    }

    #[test]
    fn hit_maps_each_rect_back_to_its_index() {
        let mut tb = sample(1);
        tb.options = (0..12)
            .map(|i| Choice {
                name: format!("{i}"),
                glyph: None,
            })
            .collect();
        tb.option_cols = 3;
        let lay = layout(&tb, Rect::new(10, 20, width(1), height(&tb)));
        for (i, r) in lay.tools.iter().enumerate() {
            assert_eq!(hit(&lay, r.x, r.y), Some(Hit::Tool(i)));
            assert_eq!(hit(&lay, r.right() - 1, r.bottom() - 1), Some(Hit::Tool(i)));
        }
        for (i, r) in lay.options.iter().enumerate() {
            assert_eq!(hit(&lay, r.x, r.y), Some(Hit::Option(i)));
            assert_eq!(
                hit(&lay, r.right() - 1, r.bottom() - 1),
                Some(Hit::Option(i))
            );
            assert!(lay.well.inset(WELL_EDGE).contains(r.x, r.y));
            assert!(
                lay.well
                    .inset(WELL_EDGE)
                    .contains(r.right() - 1, r.bottom() - 1)
            );
        }
        assert_eq!(hit(&lay, lay.well.x, lay.well.y), None, "the well's frame");
        assert_eq!(lay.options[3].y, lay.options[0].bottom(), "three per row");
    }

    #[test]
    fn access_names_the_tools_and_marks_the_current_and_the_option() {
        let tb = sample(1);
        let lay = layout(&tb, Rect::new(0, 0, width(1), height(&tb)));
        let mut tree = Tree::new(access::node(Role::Window, lay.bounds));
        access(&tb, &lay, &mut tree, access::ROOT);
        let toggled = |role, name: &str| {
            let id = tree.find(role, name).expect(name);
            tree.get(id).unwrap().toggled()
        };
        assert_eq!(toggled(Role::Button, "Tool 0"), Some(Toggled::True));
        assert_eq!(toggled(Role::Button, "Tool 1"), Some(Toggled::False));
        assert_eq!(toggled(Role::RadioButton, "Size 1"), Some(Toggled::True));
        assert_eq!(toggled(Role::RadioButton, "Size 0"), Some(Toggled::False));
    }

    #[test]
    fn access_returns_the_focused_tool_else_the_toolbar() {
        for (focus, want) in [(None, None), (Some(4), Some("Tool 4"))] {
            let tb = ToolBox { focus, ..sample(1) };
            let lay = layout(&tb, Rect::new(0, 0, width(1), height(&tb)));
            let mut tree = Tree::new(access::node(Role::Window, lay.bounds));
            let at = access(&tb, &lay, &mut tree, access::ROOT);
            let n = tree.get(at).unwrap();
            match want {
                Some(name) => assert_eq!(n.label(), Some(name)),
                None => assert_eq!(n.role(), Role::Toolbar),
            }
        }
    }
}
