//! The Explorer bar's frame: a title strip with a close box, a line under it, and the splitter
//! between the bar and the view. The host fills the body. The navigation pane ([`nav_layout`]) is
//! the same bar without a strip or close box.

use crate::access::accesskit::{NodeId, Role};
use crate::access::{self, Tree};
use crate::controls::metrics::{BarMetrics, ControlMetrics};
use crate::look::Paint;
use crate::look::widgets::explorerbar as look;
use crate::pointer::{Interaction, Shape};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer};

pub const SPLITTER_W: i32 = 4;
/// A press takes the divider and [`NAV_GRAB`] px right of it, clear of the pane's scrollbar.
pub const NAV_DIVIDER_W: i32 = 1;
pub const NAV_GRAB: i32 = 4;

pub const MIN_W: i32 = 100;

/// The width the Folders tree and the task pane open at, splitter excluded.
pub const DEFAULT_W: i32 = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplorerBar {
    pub title: String,
    pub width: i32,
    pub hot_close: bool,
    /// The title in grey: the bar is drawn but has nothing behind it.
    pub greyed: bool,
}

impl ExplorerBar {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            width: DEFAULT_W,
            hot_close: false,
            greyed: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub frame: Rect,
    pub header: Rect,
    pub close: Rect,
    pub body: Rect,
    pub splitter: Rect,
    /// From the strip's left edge, and below its middle.
    pub title_x: i32,
    pub title_dy: i32,
    /// Set by [`nav_layout`]: no strip, no close box.
    pub nav: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Close,
    Splitter,
    Body,
    Nothing,
}

impl Hit {
    pub fn shape(self) -> Shape {
        match self {
            Hit::Splitter => Shape::ColResize,
            Hit::Close | Hit::Body | Hit::Nothing => Shape::Default,
        }
    }
}

/// `r` spans the bar and its splitter. The bar never takes more than `r` leaves after the
/// splitter, even when that is under [`MIN_W`].
pub fn layout(eb: &ExplorerBar, r: Rect, cm: &ControlMetrics) -> Layout {
    let BarMetrics {
        ring,
        header: header_h,
        line,
        title_x,
        title_dy,
        close_w,
        close_h,
        close_right,
        close_top,
    } = cm.bar;
    let width = eb.width.max(MIN_W).min((r.width - SPLITTER_W).max(0));
    let header = Rect::new(r.x, r.y + ring, width, header_h);
    Layout {
        frame: r,
        header,
        close: Rect::new(
            header.right() - close_right,
            header.y + close_top,
            close_w,
            close_h,
        ),
        body: Rect::new(
            r.x + ring,
            header.bottom() + line,
            (width - 2 * ring).max(0),
            (r.bottom() - ring - header.bottom() - line).max(0),
        ),
        splitter: Rect::new(r.x + width, r.y, SPLITTER_W, r.height),
        title_x,
        title_dy,
        nav: false,
    }
}

/// `r` spans the pane and its divider.
pub fn nav_layout(eb: &ExplorerBar, r: Rect) -> Layout {
    let width = eb.width.max(MIN_W).min((r.width - NAV_DIVIDER_W).max(0));
    Layout {
        frame: r,
        header: Rect::new(r.x, r.y, width, 0),
        close: Rect::new(r.x + width, r.y, 0, 0),
        body: Rect::new(r.x, r.y, width, r.height),
        splitter: Rect::new(r.x + width, r.y, NAV_DIVIDER_W, r.height),
        title_x: 0,
        title_dy: 0,
        nav: true,
    }
}

/// Nothing outside the frame hits, even where a squeezed bar's X pokes past it.
pub fn hit(lay: &Layout, x: i32, y: i32) -> Hit {
    if lay.nav && grip(lay).contains(x, y) {
        return Hit::Splitter;
    }
    if !lay.frame.contains(x, y) {
        Hit::Nothing
    } else if lay.close.contains(x, y) {
        Hit::Close
    } else if grip(lay).contains(x, y) {
        Hit::Splitter
    } else if lay.body.contains(x, y) {
        Hit::Body
    } else {
        Hit::Nothing
    }
}

/// Where a press takes the splitter: from the body's edge to the view.
pub fn grip(lay: &Layout) -> Rect {
    if lay.nav {
        let s = lay.splitter;
        return Rect::new(s.x, s.y, s.width + NAV_GRAB, s.height);
    }
    let x = lay.body.right().min(lay.splitter.x);
    Rect::new(
        x,
        lay.splitter.y,
        lay.splitter.right() - x,
        lay.splitter.height,
    )
}

/// The host adds the body's nodes under the pane it returns.
pub fn access(eb: &ExplorerBar, lay: &Layout, tree: &mut Tree, parent: NodeId) -> NodeId {
    let pane = tree.push(
        parent,
        "left bar",
        access::named(Role::Pane, lay.frame, &eb.title),
    );
    if lay.nav {
        return pane;
    }
    let close = lay.close.intersect(&lay.frame);
    tree.push(
        pane,
        "close",
        access::named(Role::Button, close, &tr!("close")),
    );
    pane
}

/// Leaves the body to the host.
pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    eb: &ExplorerBar,
    lay: &Layout,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    if lay.nav {
        return draw_nav(c, p, lay);
    }
    c.with_clip(lay.frame.scaled(s), |c| {
        let head = lay.header.scaled(s);
        let bar = Rect::new(lay.frame.x, lay.frame.y, lay.header.width, lay.frame.height);
        look::draw_strip(c, p, bar.scaled(s), head);
        c.fill_rect(lay.splitter.scaled(s), cs.button_face);
        let title = Rect::new(
            head.x + lay.title_x * s,
            head.y + lay.title_dy * s,
            (lay.close.x - lay.header.x - lay.title_x) * s,
            head.height,
        );
        let ink = if eb.greyed {
            cs.gray_text
        } else {
            cs.button_text
        };
        let shown = text.ellipsize(&eb.title, title.width, false, px);
        text.pinned(shown.lang)
            .draw(c, title, &shown.text, false, ink, Align::Left, px);
        let ptr = if eb.hot_close {
            Interaction::Hot
        } else {
            Interaction::Idle
        };
        look::draw_close(c, p, lay.close.scaled(s), ptr);
    });
}

fn draw_nav(c: &mut Canvas, p: &Paint, lay: &Layout) {
    let Paint { cs, s, .. } = *p;
    c.fill_rect(lay.body.scaled(s), cs.window);
    let line = match p.look.style().and_then(|st| st.panes) {
        Some(panes) => panes.nav_edge,
        None => cs.button_face,
    };
    c.fill_rect(lay.splitter.scaled(s), line);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;
    use crate::theme::{FontConfig, Theme};

    const CM: ControlMetrics = ControlMetrics::CLASSIC;
    const TITLE_X: i32 = 8;

    const BAR: Rect = Rect::new(0, 83, 204, 300);
    const HEADER_Y: i32 = 85;
    const SPLITTER_X: i32 = 200;
    const X_LEFT: i32 = 183;
    const X_TOP: i32 = 90;

    fn bar() -> ExplorerBar {
        ExplorerBar::new("Folders")
    }

    #[test]
    fn layout_puts_the_header_under_the_etch_and_the_splitter_at_200() {
        let lay = layout(&bar(), BAR, &CM);
        assert_eq!(lay.header, Rect::new(0, HEADER_Y, 200, 20));
        assert_eq!(lay.splitter, Rect::new(SPLITTER_X, 83, 4, 300));
        assert_eq!(lay.body, Rect::new(2, 107, 196, 274));
        assert_eq!((lay.close.x + 4, lay.close.y + 3), (X_LEFT, X_TOP));
        assert_eq!((lay.close.width, lay.close.height), (16, 14));
    }

    #[test]
    fn a_dragged_width_moves_the_splitter_and_stops_at_min_w() {
        let mut eb = bar();
        eb.width = 300;
        let lay = layout(&eb, Rect::new(0, 83, 400, 300), &CM);
        assert_eq!(lay.splitter.x, 300);
        assert_eq!(lay.header.width, 300);
        eb.width = 20;
        assert_eq!(layout(&eb, BAR, &CM).header.width, MIN_W);
        eb.width = 9999;
        assert_eq!(layout(&eb, BAR, &CM).header.width, 200);
    }

    #[test]
    fn a_rect_narrower_than_min_w_shrinks_the_bar_to_fit() {
        let r = Rect::new(20, 83, 60, 300);
        let lay = layout(&bar(), r, &CM);
        assert_eq!(lay.header.width, 56);
        assert_eq!(lay.body.width, 52);
        assert_eq!(lay.splitter, Rect::new(76, 83, 4, 300));
        let lay = layout(&bar(), Rect::new(20, 83, 2, 300), &CM);
        assert_eq!(lay.header.width, 0);
        assert_eq!(lay.splitter.x, 20);
        assert_eq!(hit(&lay, lay.close.x, lay.close.y + 1), Hit::Nothing);
    }

    #[test]
    fn a_squeezed_bar_draws_nothing_outside_its_rect() {
        crate::pins::fonts();
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let mut eb = bar();
        eb.hot_close = true;
        let sentinel = crate::theme::Color::rgb(1, 2, 3);
        for w in [60, 30, 12] {
            let r = Rect::new(40, 0, w, 60);
            let lay = layout(&eb, r, &CM);
            let mut c = Canvas::new(160, 60);
            c.fill_rect(c.bounds(), sentinel);
            draw(
                &mut c,
                &text,
                &classic_paint(cs, 1),
                &eb,
                &lay,
                theme.fonts.size_px,
            );
            for y in 0..60 {
                for x in (0..40).chain(r.right()..160) {
                    assert_eq!(
                        c.get(x, y),
                        sentinel.argb(),
                        "({x}, {y}) stays untouched at width {w}"
                    );
                }
            }
        }
    }

    #[test]
    fn access_names_the_pane_and_gives_its_close_box_a_button() {
        let lay = layout(&bar(), BAR, &CM);
        let mut t = Tree::window("Explorer", (400, 400));
        let pane = access(&bar(), &lay, &mut t, access::ROOT);
        assert_eq!(t.get(pane).map(|n| n.role()), Some(Role::Pane));
        assert_eq!(t.get(pane).and_then(|n| n.label()), Some("Folders"));
        let close = t.find(Role::Button, "Close").expect("the close box's node");
        let kids = t.get(pane).map(|n| n.children().to_vec());
        assert_eq!(kids, Some(vec![close]));
    }

    #[test]
    fn hit_finds_the_x_the_splitter_and_the_body() {
        let lay = layout(&bar(), BAR, &CM);
        assert_eq!(hit(&lay, X_LEFT + 1, X_TOP + 1), Hit::Close);
        assert_eq!(hit(&lay, 201, 200), Hit::Splitter);
        assert_eq!(hit(&lay, 100, 200), Hit::Body);
        assert_eq!(hit(&lay, 10, 92), Hit::Nothing);
        assert_eq!(hit(&lay, lay.close.x - 1, 92), Hit::Nothing);
    }

    #[test]
    fn the_grip_runs_from_the_body_to_the_view_in_every_look() {
        use crate::interface::Interface;
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let cm = crate::interfaces::theme_for(look).controls();
            let lay = layout(&bar(), BAR, &cm);
            let y = lay.body.y + 10;
            assert_eq!(
                hit(&lay, lay.body.right() - 1, y),
                Hit::Body,
                "{look:?}: the body's last column"
            );
            for x in lay.body.right()..lay.splitter.right() {
                assert_eq!(hit(&lay, x, y), Hit::Splitter, "{look:?}: x {x}");
            }
            assert_eq!(
                hit(&lay, lay.splitter.right(), y),
                Hit::Nothing,
                "{look:?}: the view's first column"
            );
        }
    }

    #[test]
    fn only_the_splitter_shows_the_sideways_arrow() {
        assert_eq!(Hit::Splitter.shape(), Shape::ColResize);
        for h in [Hit::Close, Hit::Body, Hit::Nothing] {
            assert_eq!(h.shape(), Shape::Default, "{h:?}");
        }
    }

    #[test]
    fn draw_lays_the_x_and_the_title_in_the_header() {
        crate::pins::fonts();
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let px = theme.fonts.size_px;
        let eb = bar();
        let lay = layout(&eb, BAR, &CM);
        let mut c = Canvas::new(204, 383);
        draw(&mut c, &text, &classic_paint(cs, 1), &eb, &lay, px);
        let ink = cs.button_text.argb();
        let face = cs.button_face.argb();
        assert_eq!(c.get(100, 83), cs.button_shadow.argb());
        assert_eq!(c.get(100, 84), cs.button_hilight.argb());
        assert_eq!(c.get(100, 85), face);
        assert_eq!(c.get(100, 104), face);
        assert_eq!(c.get(X_LEFT + 3, X_TOP + 3), ink);
        assert_eq!(c.get(X_LEFT, X_TOP), ink);
        assert_eq!(c.get(X_LEFT + 7, X_TOP + 6), ink);
        assert_eq!(c.get(X_LEFT - 1, X_TOP), face);
        assert_eq!(c.get(lay.close.x, lay.close.y), face);
        let mut hot = eb.clone();
        hot.hot_close = true;
        draw(&mut c, &text, &classic_paint(cs, 1), &hot, &lay, px);
        assert_eq!(c.get(lay.close.x, lay.close.y), cs.button_hilight.argb());
        assert!((85..105).any(|y| c.get(TITLE_X, y) == ink));
        assert!((85..105).all(|y| c.get(TITLE_X - 1, y) == face));
    }

    #[test]
    fn the_bar_wears_an_etched_ring_and_a_line_under_its_header() {
        const LEFT: [i32; 2] = [0, 1];
        const RIGHT: [i32; 2] = [198, 199];
        const HEADER_ROW: i32 = 95;
        const LINE_Y: i32 = 105;
        const BOTTOM: [i32; 2] = [381, 382];
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let lay = layout(&bar(), BAR, &CM);
        let sentinel = crate::theme::Color::rgb(1, 2, 3);
        let mut c = Canvas::new(204, 383);
        c.fill_rect(c.bounds(), sentinel);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &bar(),
            &lay,
            theme.fonts.size_px,
        );
        let (sh, hi) = (cs.button_shadow.argb(), cs.button_hilight.argb());
        for y in [HEADER_ROW, 200] {
            assert_eq!(c.get(LEFT[0], y), sh, "left shadow at y {y}");
            assert_eq!(c.get(LEFT[1], y), hi, "left hilight at y {y}");
            assert_eq!(c.get(RIGHT[0], y), sh, "right shadow at y {y}");
            assert_eq!(c.get(RIGHT[1], y), hi, "right hilight at y {y}");
        }
        assert_eq!(c.get(100, BOTTOM[0]), sh);
        assert_eq!(c.get(100, BOTTOM[1]), hi);
        assert_eq!(c.get(1, LINE_Y), hi, "the ring's hilight column");
        assert_eq!(c.get(2, LINE_Y), sh);
        assert_eq!(c.get(197, LINE_Y), sh);
        assert_eq!(c.get(1, LINE_Y + 1), hi);
        assert_eq!(c.get(197, LINE_Y + 1), hi);
        assert_eq!(c.get(RIGHT[0], LINE_Y + 1), sh);
        assert_eq!(lay.body.x, 2);
        assert_eq!(lay.body.y, LINE_Y + 2);
        assert_eq!(c.get(lay.body.x, lay.body.y), sentinel.argb());
        assert_eq!(
            c.get(lay.body.right() - 1, lay.body.bottom() - 1),
            sentinel.argb()
        );
    }

    #[test]
    fn a_greyed_bar_writes_its_title_in_gray_text() {
        crate::pins::fonts();
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let px = theme.fonts.size_px;
        let mut eb = ExplorerBar::new("Search");
        eb.greyed = true;
        let lay = layout(&eb, BAR, &CM);
        let mut c = Canvas::new(204, 383);
        draw(&mut c, &text, &classic_paint(cs, 1), &eb, &lay, px);
        assert!((85..105).any(|y| c.get(TITLE_X, y) == cs.gray_text.argb()));
        assert!((85..105).all(|y| c.get(TITLE_X, y) != cs.button_text.argb()));
    }

    #[test]
    fn the_close_box_doubles_at_text_200() {
        use crate::interface::Interface;
        use crate::interfaces::theme_for;
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let one = theme_for(i);
            let two = one.with_text_size(200);
            let r = Rect::new(0, 0, 204, 120);
            let (a, b) = (
                layout(&bar(), r, &one.controls()),
                layout(&bar(), r, &two.controls()),
            );
            let at = format!("{i:?}");
            assert_eq!(
                (b.close.width, b.close.height),
                (2 * a.close.width, 2 * a.close.height),
                "{at}"
            );
            assert!(
                b.close.y >= b.header.y && b.close.bottom() <= b.header.bottom(),
                "{at}"
            );
            let p = two.paint();
            for ptr in [Interaction::Idle, Interaction::Hot] {
                let mut c = Canvas::new(b.close.width as u32, b.close.height as u32);
                c.fill_rect(c.bounds(), two.colors.button_face);
                let box_ = Rect::new(0, 0, b.close.width, b.close.height);
                look::draw_close(&mut c, &p, box_, ptr);
                got.push((format!("{at} {ptr:?}"), crate::pins::fnv(&c)));
            }
        }
        let cs = Theme::default().colors;
        let ink = |k: i32| {
            let mut c = Canvas::new(32, 28);
            c.fill_rect(c.bounds(), cs.button_face);
            look::draw_close(
                &mut c,
                &classic_paint(&cs, 1),
                Rect::new(0, 0, 16 * k, 14 * k),
                Interaction::Idle,
            );
            c.pixels
                .iter()
                .filter(|&&px| px == cs.button_text.argb())
                .count()
        };
        assert_eq!(ink(2), 4 * ink(1), "the Classic mark's every pixel doubles");
        crate::pins::check("explorerbar/close_text_200", &got);
    }

    #[test]
    fn the_close_box_grows_with_the_text_and_is_hit_all_over() {
        use crate::interface::Interface;
        use crate::interfaces::theme_for;
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let at_100 = layout(&bar(), BAR, &theme_for(i).controls()).close;
            for pct in [125, 150, 175, 200] {
                let theme = theme_for(i).with_text_size(pct);
                let at = format!("{i:?} at {pct}%");
                let lay = layout(&bar(), BAR, &theme.controls());
                let (r, u) = (lay.close, theme.text);
                assert_eq!(
                    (r.width, r.height),
                    u.size((at_100.width, at_100.height)),
                    "{at}"
                );
                assert!(
                    r.y >= lay.header.y && r.bottom() <= lay.header.bottom(),
                    "{at}"
                );
                assert!(r.right() <= lay.header.right(), "{at}");
                for (x, y) in [(r.x, r.y), (r.right() - 1, r.bottom() - 1)] {
                    assert_eq!(hit(&lay, x, y), Hit::Close, "{at}: ({x}, {y})");
                }
                let mut c = Canvas::new(r.width as u32, r.height as u32);
                c.fill_rect(c.bounds(), theme.colors.button_face);
                let face = c.get(0, 0);
                let all = Rect::new(0, 0, r.width, r.height);
                look::draw_close(&mut c, &theme.paint(), all, Interaction::Idle);
                let inked: Vec<(i32, i32)> = (0..r.height)
                    .flat_map(|y| (0..r.width).map(move |x| (x, y)))
                    .filter(|&(x, y)| c.get(x, y) != face)
                    .collect();
                let middle = |side: i32, v: Vec<i32>| {
                    let (lo, hi) = (v.iter().min().unwrap(), v.iter().max().unwrap() + 1);
                    (lo + hi - side).abs() <= 3
                };
                assert!(middle(r.width, inked.iter().map(|p| p.0).collect()), "{at}");
                assert!(
                    middle(r.height, inked.iter().map(|p| p.1).collect()),
                    "{at}"
                );
            }
        }
    }

    #[test]
    fn the_nav_pane_has_no_strip_or_close_box() {
        let lay = nav_layout(&bar(), BAR);
        assert_eq!(
            lay.body,
            Rect::new(0, 83, 200, 300),
            "the body the bar's whole height"
        );
        assert_eq!(lay.splitter, Rect::new(SPLITTER_X, 83, 1, 300));
        assert_eq!(hit(&lay, 10, 84), Hit::Body);
        assert_eq!(
            hit(&lay, SPLITTER_X - 1, 200),
            Hit::Body,
            "the pane's scrollbar keeps it"
        );
        for x in SPLITTER_X..=SPLITTER_X + NAV_GRAB {
            assert_eq!(hit(&lay, x, 200), Hit::Splitter, "x {x}");
        }
        assert_eq!(
            hit(&lay, SPLITTER_X + NAV_GRAB + 1, 200),
            Hit::Nothing,
            "the view's from there"
        );
        let mut t = Tree::window("Explorer", (400, 400));
        let pane = access(&bar(), &lay, &mut t, access::ROOT);
        assert_eq!(
            t.get(pane).map(|n| n.children().len()),
            Some(0),
            "no close box"
        );
    }

    #[test]
    fn the_nav_splitter_wears_the_looks_line() {
        use crate::interface::Interface;
        let text = TextRenderer::load(&FontConfig::default());
        for mode in crate::glass::Mode::ALL {
            let g = crate::glass::Settings {
                mode,
                ..Default::default()
            };
            let theme =
                crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
            let lay = nav_layout(&bar(), BAR);
            let mut c = Canvas::new(204, 383);
            draw(&mut c, &text, &theme.paint(), &bar(), &lay, 12);
            let edge = theme
                .look
                .style()
                .and_then(|st| st.panes)
                .map(|p| p.nav_edge);
            let (x, y) = (lay.splitter.x, 200);
            assert_eq!(c.get(x - 1, y), theme.colors.window.argb(), "{mode:?}");
            assert_eq!(Some(c.get(x, y)), edge.map(|e| e.argb()), "{mode:?}");
            assert_eq!(c.get(x + 1, y), 0, "{mode:?}: nothing past the divider");
            assert_eq!(
                c.get(10, 90),
                theme.colors.window.argb(),
                "{mode:?}: no strip"
            );
        }
        let theme = Theme::default();
        let mut c = Canvas::new(204, 383);
        let lay = nav_layout(&bar(), BAR);
        draw(
            &mut c,
            &text,
            &classic_paint(&theme.colors, 1),
            &bar(),
            &lay,
            12,
        );
        assert_eq!(c.get(lay.splitter.x, 200), theme.colors.button_face.argb());
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_explorerbar_blue() {
        for v in crate::blue::Variant::ALL {
            let theme = crate::interfaces::blue_theme(v);
            let text = TextRenderer::load(&theme.fonts);
            let p = theme.paint();
            let mut c = Canvas::new(204, 120);
            for (i, ptr) in [Interaction::Idle, Interaction::Hot, Interaction::Pressed]
                .into_iter()
                .enumerate()
            {
                let lay = layout(
                    &bar(),
                    Rect::new(0, i as i32 * 40, 204, 40),
                    &theme.look.controls_at_100(),
                );
                c.fill_rect(lay.body, theme.colors.window);
                draw(&mut c, &text, &p, &bar(), &lay, theme.fonts.size_px);
                look::draw_close(&mut c, &p, lay.close, ptr);
            }
            crate::raster::write_preview(
                &c,
                &format!("explorerbar-blue-{}-preview.png", v.as_str()),
            );
        }
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_explorerbar() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let eb = bar();
        let lay = layout(&eb, Rect::new(0, 0, 210, 30), &CM);
        let mut c = Canvas::new(210, 30);
        c.fill_rect(c.bounds(), theme.colors.window);
        draw(
            &mut c,
            &text,
            &classic_paint(&theme.colors, 1),
            &eb,
            &lay,
            theme.fonts.size_px,
        );
        crate::raster::write_preview(&c, "explorerbar-preview.png");
    }
}
