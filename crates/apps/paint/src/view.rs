//! The main window: where its parts sit, how they are drawn, and the access tree.

use super::*;
use crate::art;
use crate::doc::{FillStyle, TOOLS};
use crate::mapping::{self, Map, Zoom};
use crate::shapes::{Brush, Tip};
use reprisekit::access::ROOT;
use reprisekit::controls::menubar;
use reprisekit::controls::multiedit::Pos;
use reprisekit::controls::palette::{self, Palette};
use reprisekit::controls::scrollview::{self, Frame, Hit};
use reprisekit::controls::statusbar::{self, Panel, Slider, StatusBar};
use reprisekit::controls::toolbox::{self, ToolBox};
use reprisekit::look::widgets::{draw_picture_marquee, draw_scroll_corner, draw_workspace};
use reprisekit::textedit::TextSpot;
use reprisekit::theme::{Color, packed};
use reprisekit::trackbar::TrackBar;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};

/// At 100% text; it grows with the text size.
pub const INITIAL_SIZE: (i32, i32) = (640, 480);
pub const MIN_SIZE: (i32, i32) = (240, 320);

/// The status bar's position and size fields at 100% text.
const FIELD_W: i32 = 96;
/// The status bar's zoom field and the zoom slider's channel at 100% text.
const ZOOM_FIELD_W: i32 = 64;
const ZOOM_SLIDER_W: i32 = 100;

/// The gap between the view's corner and the picture's.
pub const MARGIN: i32 = 4;

/// The zooms the slider and Zoom In and Out step through; Fit to Window also sets others.
pub const ZOOMS: [Zoom; 10] = [
    Zoom::over(10),
    Zoom::over(5),
    Zoom::over(3),
    Zoom::over(2),
    ACTUAL,
    Zoom::times(2),
    Zoom::times(3),
    Zoom::times(4),
    Zoom::times(6),
    Zoom::times(8),
];
pub const ACTUAL: Zoom = Zoom::times(1);
/// The most picture px a device px takes a side at Fit to Window.
pub(crate) const MOST_OVER: i32 = 100;
/// Picture px averaged a side, at most, for a device px below 100%.
const SAMPLES: i32 = 3;

/// The step of [`ZOOMS`] at `zoom` or the first past it.
pub(crate) fn zoom_step(zoom: Zoom) -> usize {
    ZOOMS.iter().position(|&z| z >= zoom).unwrap_or(ZOOMS.len() - 1)
}

pub const MAGNIFY: [i32; 5] = [1, 2, 4, 6, 8];

/// Grid lines between pixels from this zoom up.
pub const GRID_FROM: i32 = 4;

const GRID_INK: u32 = 0xFF80_8080;
/// Behind a picture's transparent pixels. The cell's side is in logical px.
pub(crate) const CHECK: [u32; 2] = [0xFFFF_FFFF, 0xFFCC_CCCC];
const CHECK_CELL: i32 = 8;
pub(crate) const PALETTE_ROWS: usize = 2;

pub const WIDTHS: [i32; 5] = [1, 2, 3, 4, 5];
pub const ERASERS: [i32; 4] = [4, 6, 8, 10];
pub const SPRAYS: [i32; 3] = [4, 8, 12];
pub const TIPS: [(Tip, i32); 12] = [
    (Tip::Round, 7),
    (Tip::Round, 4),
    (Tip::Round, 1),
    (Tip::Square, 8),
    (Tip::Square, 5),
    (Tip::Square, 2),
    (Tip::Slash, 8),
    (Tip::Slash, 5),
    (Tip::Slash, 2),
    (Tip::Backslash, 8),
    (Tip::Backslash, 5),
    (Tip::Backslash, 2),
];
pub const FILLS: [FillStyle; 3] = [FillStyle::Outline, FillStyle::Both, FillStyle::Fill];

/// Logical px.
#[derive(Clone, Copy, Debug)]
pub struct Lay {
    /// The ribbon, when the look shows it; the tool box and colour box are then empty.
    pub ribbon: Option<Rect>,
    pub tools: Rect,
    /// The part of `area` the picture shows in.
    pub view: Rect,
    pub frame: Frame,
    pub bars: scrollview::Layout,
    pub colors: Rect,
    pub status: Option<Rect>,
    /// The picture's top-left corner on the window.
    pub origin: (i32, i32),
    pub map: Map,
}

/// What typing in the text box, a drag on the picture and the pointer over it change of the window.
pub(crate) struct Marked {
    view: Rect,
    /// The text box or [`Doc::marks`] with its ring, past the view too.
    field: Rect,
    status: Option<(StatusBar, Rect)>,
}

impl Marked {
    /// `None` when the window has to draw whole. `drew`: in the field too, not the status bar alone.
    pub(crate) fn changed(&self, was: &Marked, drew: bool, ctx: &Ctx) -> Option<Vec<Rect>> {
        let mut rects =
            statusbar::changed(was.status.as_ref(), self.status.as_ref(), ctx.theme.text)?;
        if drew {
            rects.push(was.field.join(&self.field).intersect(&self.view));
        }
        rects.retain(|r| !r.is_empty());
        Some(rects)
    }
}

/// At one scale, kept until the scale changes.
#[derive(Default)]
pub struct Glyphs(pub(crate) RefCell<Option<(i32, Vec<Canvas>)>>);

impl Glyphs {
    pub(crate) fn tools(&self, s: i32) -> Vec<Canvas> {
        let mut slot = self.0.borrow_mut();
        if slot.as_ref().is_none_or(|(at, _)| *at != s) {
            *slot = Some((s, TOOLS.iter().map(|&t| art::tool_glyph(t, s)).collect()));
        }
        slot.as_ref().map(|(_, g)| g.clone()).unwrap_or_default()
    }
}

pub fn tool_name(t: Tool) -> String {
    match t {
        Tool::FreeSelect => tr!("tool-free-select"),
        Tool::Select => tr!("tool-select"),
        Tool::Eraser => tr!("tool-eraser"),
        Tool::Fill => tr!("tool-fill"),
        Tool::Picker => tr!("tool-picker"),
        Tool::Magnifier => tr!("tool-magnifier"),
        Tool::Pencil => tr!("tool-pencil"),
        Tool::Brush => tr!("tool-brush"),
        Tool::Airbrush => tr!("tool-airbrush"),
        Tool::Text => tr!("tool-text"),
        Tool::Line => tr!("tool-line"),
        Tool::Curve => tr!("tool-curve"),
        Tool::Rect => tr!("tool-rect"),
        Tool::Polygon => tr!("tool-polygon"),
        Tool::Ellipse => tr!("tool-ellipse"),
        Tool::RoundRect => tr!("tool-round-rect"),
    }
}

fn tool_hint(t: Tool) -> String {
    match t {
        Tool::FreeSelect => tr!("hint-free-select"),
        Tool::Select => tr!("hint-select"),
        Tool::Eraser => tr!("hint-eraser"),
        Tool::Fill => tr!("hint-fill"),
        Tool::Picker => tr!("hint-picker"),
        Tool::Magnifier => tr!("hint-magnifier"),
        Tool::Pencil => tr!("hint-pencil"),
        Tool::Brush => tr!("hint-brush"),
        Tool::Airbrush => tr!("hint-airbrush"),
        Tool::Text => tr!("hint-text"),
        Tool::Line => tr!("hint-line", shift = reprisekit::keycap::shown_chord("Shift")),
        Tool::Curve => tr!("hint-curve"),
        Tool::Rect => tr!("hint-rect", shift = reprisekit::keycap::shown_chord("Shift")),
        Tool::Polygon => tr!("hint-polygon"),
        Tool::Ellipse => tr!("hint-ellipse", shift = reprisekit::keycap::shown_chord("Shift")),
        Tool::RoundRect => tr!("hint-round-rect", shift = reprisekit::keycap::shown_chord("Shift")),
    }
}

/// The options well's rows for a tool, and which one is picked.
pub enum Options {
    None,
    /// What a moved selection covers.
    Opaque,
    /// For the Text tool.
    TextOpaque,
    Eraser,
    Zoom,
    Tips,
    Spray,
    Widths,
    Fills,
}

pub fn options_of(tool: Tool) -> Options {
    match tool {
        Tool::Select | Tool::FreeSelect => Options::Opaque,
        Tool::Text => Options::TextOpaque,
        Tool::Eraser => Options::Eraser,
        Tool::Magnifier => Options::Zoom,
        Tool::Brush => Options::Tips,
        Tool::Airbrush => Options::Spray,
        Tool::Line | Tool::Curve => Options::Widths,
        Tool::Rect | Tool::Polygon | Tool::Ellipse | Tool::RoundRect => Options::Fills,
        Tool::Fill | Tool::Picker | Tool::Pencil => Options::None,
    }
}

impl Paint {
    pub(crate) fn bar_layout(&self, ctx: &Ctx) -> menubar::Layout {
        self.bar
            .layout(
                &ctx.text,
                ctx.theme.fonts.size_px,
                Rect::new(0, 0, ctx.size.0, ctx.size.1),
                &ctx.theme.controls(),
            )
            .reaching(ctx.menu_within())
    }

    pub(crate) fn lay(&self, ctx: &Ctx) -> Lay {
        let cm = ctx.theme.controls();
        let (w, h) = ctx.size;
        let ribbon = crate::ribbon::shown(&ctx.theme)
            .then(|| self.ribbon_layout(Rect::new(0, 0, w, 0), ctx).bounds);
        let top = ribbon.map_or_else(|| menubar::bar_h(&cm), |r| r.bottom());
        let status_h = if self.kept.status_bar { statusbar::height(&cm) } else { 0 };
        let (boxes_w, palette_h) = match ribbon {
            Some(_) => (0, 0),
            None => {
                let k = self.box_unit(ctx);
                (toolbox::width(k), palette::height(k))
            }
        };
        let colors = Rect::new(0, h - status_h - palette_h, w, palette_h);
        let tools = Rect::new(0, top, boxes_w, colors.y - top);
        let area = Rect::new(tools.right(), top, w - tools.right(), colors.y - top);
        let area = self.below_fonts(area, ctx);
        let (pw, ph) = self.extent();
        let frame =
            Frame { inside: area, reach: (area.x + pw, area.y + ph), bar: cm.scroll, edge: 0 };
        let bars = scrollview::layout(&frame, area, cm.scroll);
        let view = bars.clip;
        let ((left, up), (across, down)) = (self.scroll.offset(), frame.range());
        let origin = (view.x + MARGIN - left.clamp(0, across), view.y + MARGIN - up.clamp(0, down));
        Lay {
            ribbon,
            tools,
            view,
            frame,
            bars,
            colors,
            status: (status_h > 0).then(|| Rect::new(0, h - status_h, w, status_h)),
            origin,
            map: Map::new(self.d(), self.zoom, origin),
        }
    }

    /// `area` less the rows the open Fonts bar covers along its top edge.
    fn below_fonts(&self, area: Rect, ctx: &Ctx) -> Rect {
        let Some(bar) = self.fonts.as_ref().and(ctx.child_over(crate::FONTS)) else {
            return area;
        };
        let cover = bar.intersect(&area);
        let down = cover.bottom() - area.y;
        if cover.is_empty() || bar.y > area.y || down >= area.height {
            return area;
        }
        Rect::new(area.x, area.y + down, area.width, area.height - down)
    }

    pub(crate) fn d(&self) -> f64 {
        self.fraction.unwrap_or(f64::from(self.scale))
    }

    /// The device scale moved from `before`: the scroll offsets follow to keep the picture px at
    /// the view's top-left. A sizing drag, counted in the old device px, is dropped.
    pub(crate) fn rescaled(&mut self, before: f64) {
        if self.d() != before {
            self.sizing = None;
        }
        let unit = |d: f64| Map::new(d, self.zoom, (0, 0)).unit();
        let ratio = unit(self.d()) / unit(before);
        let keep = |top: i32| match top {
            0 => 0,
            _ => MARGIN + (f64::from(top - MARGIN) * ratio).round() as i32,
        };
        self.scroll.across.top = keep(self.scroll.across.top);
        self.scroll.down.top = keep(self.scroll.down.top);
    }

    /// The zoomed picture, or the size a sizing drag would give it where that is larger, with its
    /// margins.
    pub(crate) fn extent(&self) -> (i32, i32) {
        let (w, h) = self.sizing.map_or((self.doc.img.w, self.doc.img.h), |d| {
            (d.size.0.max(self.doc.img.w), d.size.1.max(self.doc.img.h))
        });
        let unit = Map::new(self.d(), self.zoom, (0, 0)).unit();
        let len = |n: i32| (f64::from(n) * unit).ceil() as i32 + 2 * MARGIN;
        (len(w), len(h))
    }

    /// Off the picture too; the pointer's last position refines it ([`repriseapp::FinePoint`]).
    pub(crate) fn to_picture(&self, l: &Lay, x: i32, y: i32) -> (i32, i32) {
        l.map.picture_at(self.fine.at(x, y))
    }

    /// Refined as [`Paint::to_picture`] is.
    pub(crate) fn to_device(&self, l: &Lay, x: i32, y: i32) -> (i32, i32) {
        l.map.device(self.fine.at(x, y))
    }

    pub(crate) fn on_window(&self, l: &Lay, r: Rect) -> Rect {
        l.map.logical_rect(r)
    }

    pub(crate) fn bar_at(&self, l: &Lay, x: i32, y: i32, ctx: &Ctx) -> Option<Hit> {
        let thumb_min = ctx.theme.controls().thumb_min;
        self.scroll.hit(&l.frame, &l.bars, thumb_min, x, y)
    }

    pub(crate) fn tool_at(&self, l: &Lay, x: i32, y: i32, ctx: &Ctx) -> Option<toolbox::Hit> {
        if !l.tools.contains(x, y) {
            return None;
        }
        toolbox::hit(&toolbox::layout(&self.toolbox(None, ctx), l.tools), x, y)
    }

    /// In logical px, for the access tree.
    pub(crate) fn handles(&self, l: &Lay) -> sizehandles::Layout {
        sizehandles::layout(self.on_window(l, self.doc.img.bounds()))
    }

    /// On the picture's device edges, with the device px a handle px takes.
    fn device_handles(&self, m: &Map) -> (sizehandles::Layout, i32) {
        let k = mapping::chrome_scale(m.d);
        let sheet = m.device_rect(self.doc.img.bounds());
        (sizehandles::device_layout(sheet, k), k)
    }

    /// Where the window or the layer draws it.
    pub(crate) fn handle_at(&self, l: &Lay, x: i32, y: i32) -> Option<sizehandles::Handle> {
        let (lay, k) = self.device_handles(&l.map);
        let (dx, dy) = self.to_device(l, x, y);
        sizehandles::device_hit(&lay, k, dx, dy)
    }

    /// Holds both scroll offsets to their range after a zoom, resize or picture change.
    pub(crate) fn hold_scroll(&mut self, ctx: &Ctx) {
        let (f, (left, top)) = (self.lay(ctx).frame, self.scroll.offset());
        self.scroll.scroll_across(&f, left);
        self.scroll.scroll_to(&f, top);
    }

    /// The text's whole step, less while the window is too short for the whole tool box or too
    /// narrow for every swatch at it.
    pub(crate) fn box_unit(&self, ctx: &Ctx) -> i32 {
        let cm = ctx.theme.controls();
        let status_h = if self.kept.status_bar { statusbar::height(&cm) } else { 0 };
        let room = ctx.size.1 - menubar::bar_h(&cm) - status_h;
        (1..=ctx.theme.text.small())
            .rev()
            .find(|&k| {
                toolbox::height_of(TOOLS.len(), k) + palette::height(k) <= room
                    && palette::width(art::PALETTE.len(), PALETTE_ROWS, k) <= ctx.size.0
            })
            .unwrap_or(1)
    }

    /// Glyphs at scale `s`, grown with the text by whole steps; None leaves them out.
    pub(crate) fn toolbox(&self, s: Option<i32>, ctx: &Ctx) -> ToolBox {
        let unit = self.box_unit(ctx);
        let s = s.map(|s| s * unit);
        let mut glyphs = s.map(|s| self.glyphs.tools(s)).unwrap_or_default().into_iter();
        let tools = TOOLS
            .iter()
            .map(|&t| toolbox::Tool { name: tool_name(t), glyph: glyphs.next() })
            .collect();
        let (options, option, option_cols) = self.choices(s, ctx);
        ToolBox {
            tools,
            current: self.tool as usize,
            hot: self.tool_hot,
            pressed: self.tool_pressed,
            focus: match self.keys_in {
                KeysIn::Tools => Some(toolbox::Hit::Tool(self.tool_focus)),
                KeysIn::Options => option.map(toolbox::Hit::Option),
                KeysIn::Colors => None,
            },
            options,
            option_cols,
            option,
            unit,
        }
    }

    /// The current tool's choices, with glyphs as [`Paint::toolbox`], the picked one, and the
    /// columns.
    pub(crate) fn choices(
        &self,
        s: Option<i32>,
        ctx: &Ctx,
    ) -> (Vec<toolbox::Tool>, Option<usize>, usize) {
        let o = &self.doc.opts;
        let ch = |name: String, glyph: &dyn Fn(i32) -> Canvas| toolbox::Tool {
            name,
            glyph: s.map(glyph),
        };
        match options_of(self.tool) {
            Options::None => (Vec::new(), None, 1),
            back @ (Options::Opaque | Options::TextOpaque) => {
                let opaque = match back {
                    Options::Opaque => o.opaque,
                    _ => self.text.font.opaque,
                };
                (
                    vec![
                        ch(tr!("option-opaque"), &|s| art::opaque_glyph(true, s)),
                        ch(tr!("option-transparent"), &|s| art::opaque_glyph(false, s)),
                    ],
                    Some(if opaque { 0 } else { 1 }),
                    1,
                )
            }
            Options::Eraser => (
                ERASERS
                    .iter()
                    .map(|&n| ch(tr!("option-eraser", n = n), &|s| art::eraser_glyph(n, s)))
                    .collect(),
                ERASERS.iter().position(|&n| n == o.eraser),
                1,
            ),
            Options::Zoom => (
                MAGNIFY
                    .iter()
                    .map(|&n| {
                        let name = tr!("option-zoom", n = n);
                        ch(name.clone(), &|s| zoom_glyph(&name, s, ctx))
                    })
                    .collect(),
                MAGNIFY.iter().position(|&n| n == self.magnify),
                1,
            ),
            Options::Tips => (
                TIPS.iter()
                    .map(|&(tip, n)| {
                        let name = match tip {
                            Tip::Round => tr!("option-tip-round", n = n),
                            Tip::Square => tr!("option-tip-square", n = n),
                            Tip::Slash => tr!("option-tip-slash", n = n),
                            Tip::Backslash => tr!("option-tip-backslash", n = n),
                        };
                        ch(name, &|s| art::tip_glyph(tip, n, s))
                    })
                    .collect(),
                TIPS.iter().position(|&(tip, size)| Brush { tip, size } == o.brush),
                3,
            ),
            Options::Spray => (
                SPRAYS
                    .iter()
                    .map(|&n| ch(tr!("option-spray", n = n), &|s| art::spray_glyph(n, s)))
                    .collect(),
                SPRAYS.iter().position(|&n| n == o.spray),
                1,
            ),
            Options::Widths => (
                WIDTHS
                    .iter()
                    .map(|&n| ch(tr!("option-width", n = n), &|s| art::width_glyph(n, s)))
                    .collect(),
                WIDTHS.iter().position(|&n| n == o.width),
                1,
            ),
            Options::Fills => (
                FILLS
                    .iter()
                    .map(|&f| {
                        let name = match f {
                            FillStyle::Outline => tr!("option-outline"),
                            FillStyle::Both => tr!("option-both"),
                            FillStyle::Fill => tr!("option-fill"),
                        };
                        ch(name, &|s| art::fill_glyph(f, s))
                    })
                    .collect(),
                FILLS.iter().position(|&f| f == o.fill),
                1,
            ),
        }
    }

    pub(crate) fn palette(&self, ctx: &Ctx) -> Palette {
        Palette {
            swatches: self
                .wells
                .iter()
                .zip(art::PALETTE)
                .map(|(&c, (first, name))| {
                    let name = match c == first {
                        true => name(),
                        false => c.hex(),
                    };
                    (c, name)
                })
                .collect(),
            rows: PALETTE_ROWS,
            primary: packed(self.doc.primary),
            secondary: packed(self.doc.secondary),
            focus: (self.keys_in == KeysIn::Colors).then_some(self.well_focus),
            unit: self.box_unit(ctx),
        }
    }

    pub(crate) fn status(&self, l: &Lay, ctx: &Ctx) -> Option<(StatusBar, Rect)> {
        let r = l.status?;
        let pos = self
            .hover
            .map(|(x, y)| tr!("status-position", x = x.to_string(), y = y.to_string()))
            .unwrap_or_default();
        let size = self
            .sizing
            .map(|d| Rect::new(0, 0, d.size.0, d.size.1))
            .or(self.doc.sel.as_ref().map(|s| s.rect))
            .or(self.doc.dragged_box())
            .or(self.doc.text_box.map(|b| self.text.fit(b)))
            .map(|r| tr!("status-size", w = r.width.to_string(), h = r.height.to_string()));
        let panel =
            |text: String, width: i32| Panel { text, width, pad: statusbar::TEXT_PAD, icon: None };
        let hint = match (&self.saving, self.fx.applying) {
            (Some(_), _) => tr!("status-saving"),
            (None, true) if self.fx.stretching() => tr!("status-resizing"),
            (None, true) => tr!("status-applying"),
            (None, false) => tool_hint(self.tool),
        };
        let zoom = reprisekit::kit_tr!("percent", percent = l.map.zoom.percent());
        // The size pane shows only while there is a size, so the hint takes its width otherwise.
        let mut panels = vec![panel(hint, 0), panel(pos, FIELD_W)];
        panels.extend(size.map(|size| panel(size, FIELD_W)));
        panels.push(panel(zoom.clone(), ZOOM_FIELD_W));
        let bar = StatusBar {
            panels,
            grip: !ctx.maximized,
            slider: Some(Slider {
                track: TrackBar::new(zoom_step(self.zoom), ZOOMS.len()),
                width: ZOOM_SLIDER_W,
                thumb: self.zoom_thumb,
                name: tr!("status-zoom-slider"),
                values: ZOOMS.iter().map(|z| z.percent()).collect(),
                value: zoom,
            }),
        };
        Some((bar, r))
    }

    pub(crate) fn draw_main(&self, c: &mut Canvas, ctx: &Ctx) {
        let cs = &ctx.theme.colors;
        let l = self.lay(ctx);
        c.report_across(l.bars.hbar);
        let paint = ctx.theme.paint();
        let s = c.scale();
        let dev = Look { s, ..ctx.theme.paint() };
        for r in c.bounds().around(&l.view) {
            c.fill_rect(r, cs.button_face);
        }
        match self.fraction {
            Some(_) => c.clear_rect(l.view),
            None => {
                let m = Map::new(f64::from(s), self.zoom, l.origin);
                c.in_device_px(|d| draw_workspace(d, &dev, l.view.scaled(s)));
                let dv = l.view.scaled(s);
                c.with_clip(l.view, |c| c.in_device_px(|d| self.draw_picture(d, &m, dv, ctx)));
            }
        }
        c.with_clip(l.view, |c| self.draw_handles(c, &l, ctx));
        if let Some(spot) = self.text_spot(&l) {
            // A caret out of view blinks nowhere: one pixel stands for it.
            let nowhere = Rect::new(l.view.x, l.view.y, 1, 1);
            c.report_caret(self.caret_shown(&l).unwrap_or(nowhere));
            if !self.bar.is_active() && !self.ribbon.active() {
                c.report_spot(spot);
            }
        }
        if l.ribbon.is_none() {
            let mut tb = self.toolbox(Some(s), ctx);
            tb.focus = tb.focus.filter(|_| self.focus_cue);
            let tlay = toolbox::layout(&tb, l.tools);
            c.in_device_px(|d| toolbox::draw(d, &dev, &tb, &tlay));
            let mut pal = self.palette(ctx);
            pal.focus = pal.focus.filter(|_| self.focus_cue);
            let play = palette::layout(&pal, l.colors);
            c.in_device_px(|d| palette::draw(d, &dev, &pal, &play));
        }
        self.scroll.draw(c, &paint, &l.frame, &l.bars);
        if let (Some(v), Some(h)) = (l.bars.bar, l.bars.hbar) {
            draw_scroll_corner(c, &paint, Rect::new(v.x, h.y, v.width, h.height), false);
        }
        if let Some((bar, r)) = self.status(&l, ctx) {
            statusbar::draw(c, &ctx.text, &paint, &bar, r, ctx.theme.fonts.size_px);
        }
        match l.ribbon {
            Some(r) => {
                let rl = self.ribbon_layout(r, ctx);
                let px = ctx.theme.fonts.size_px;
                reprisekit::controls::ribbon::draw(c, &ctx.text, &paint, &self.ribbon, &rl, px);
            }
            None => self.bar.draw(c, &ctx.text, &ctx.theme, &self.bar_layout(ctx)),
        }
    }

    /// The open text box's fitted rect cut to the picture: what its text inks when it lands.
    pub(crate) fn text_ink_box(&self) -> Option<Rect> {
        let b = self.doc.text_box?;
        Some(self.text.fit(b).intersect(&self.doc.img.bounds()))
    }

    pub(crate) fn marked(&self, l: &Lay, ctx: &Ctx) -> Marked {
        let field = self.doc.text_box.map(|b| self.text.fit(b)).or_else(|| self.doc.marks());
        let field = field.filter(|r| !r.is_empty());
        // Its ring, and the px that a fraction rounds off.
        let field = field.map_or(Rect::default(), |r| self.on_window(l, r).inset(-2));
        Marked { view: l.view, field, status: self.status(l, ctx) }
    }

    /// The place in the open box's text by picture px `at`.
    pub(crate) fn text_pos(&self, at: (i32, i32)) -> Option<Pos> {
        let b = self.text_ink_box()?;
        Some(self.text.pos_at(at.0 - b.x, at.1 - b.y, b.width))
    }

    /// The caret may lie below [`Paint::text_ink_box`].
    fn box_and_caret(&self) -> Option<(Rect, Rect)> {
        let b = self.text_ink_box()?;
        let k = self.text.caret(b.width);
        let k = Rect::new(b.x + k.x.min(b.width - 1), b.y + k.y, 1, k.height);
        Some((b, k))
    }

    /// Empty when it lies off the picture.
    fn text_caret(&self) -> Option<Rect> {
        let (b, k) = self.box_and_caret()?;
        Some(k.intersect(&b))
    }

    /// The caret is held in the view so that the candidates stay by it. The field is the view, not
    /// the box: a box that grows with the text being composed would count as another field, which
    /// ends the composing.
    fn text_spot(&self, l: &Lay) -> Option<TextSpot> {
        let (v, k) = (l.view, l.map.logical_rect(self.box_and_caret()?.1));
        let (w, h) = (k.width.max(1), k.height.clamp(1, v.height.max(1)));
        Some(self.text.edit.spot(v, Rect::new(k.x, k.y, w, h).kept_in(v)))
    }

    /// In window px; None while none of it shows.
    fn caret_shown(&self, l: &Lay) -> Option<Rect> {
        let k = l.map.device_rect(self.text_caret()?);
        let from = |v: i32| (f64::from(v) / l.map.d).floor() as i32;
        let to = |v: i32| (f64::from(v) / l.map.d).ceil() as i32;
        let (x, y) = (from(k.x), from(k.y));
        let r = Rect::new(x, y, to(k.right()) - x, to(k.bottom()) - y).intersect(&l.view);
        (!k.is_empty() && !r.is_empty()).then_some(r)
    }

    /// With a moved selection, the text box's text, and its picked part and caret, which invert
    /// what they cover.
    pub(crate) fn shown(&self, r: Rect, caret_on: bool) -> Bitmap {
        let mut out = self.doc.composite(r);
        if let Some(b) = self.text_ink_box() {
            let moved = Rect::new(b.x - r.x, b.y - r.y, b.width, b.height);
            if self.text.font.opaque {
                out.fill_rect(moved, self.doc.secondary);
            }
            let cover = self.text.cover(b.width, b.height);
            doc::blend_cover(&mut out, moved, &cover, self.doc.primary);
            for p in self.text.picked(b.width) {
                let p = Rect::new(moved.x + p.x, moved.y + p.y, p.width, p.height);
                out.invert_rect(p.intersect(&moved));
            }
            let caret_on = caret_on && self.text.caret_shows();
            if let Some(k) = self.text_caret().filter(|_| caret_on) {
                out.invert_rect(Rect::new(k.x - r.x, k.y - r.y, k.width, k.height));
            }
        }
        out
    }

    /// What [`Paint::draw_layer_picture`] draws from, hashed: the picture through
    /// [`Paint::touched`], the view and the caret.
    pub(crate) fn layer_picture_key(&self, ctx: &Ctx) -> u64 {
        let l = self.lay(ctx);
        let (v, m) = (l.view, l.map);
        let mut h = std::hash::DefaultHasher::new();
        (self.touched, self.zoom, self.kept.grid, self.sizing.map(|d| d.size)).hash(&mut h);
        (v.x, v.y, v.width, v.height, m.origin, m.d.to_bits()).hash(&mut h);
        (self.doc.text_box.is_some() && ctx.caret_on).hash(&mut h);
        h.finish()
    }

    /// The ground, the picture and its handles at the output's own device px, over `l.view`.
    pub(crate) fn draw_layer_picture(&self, c: &mut Canvas, ctx: &Ctx) {
        let Some(d) = self.fraction else {
            return;
        };
        let l = self.lay(ctx);
        let dv = l.view.scaled_by(d);
        let m = Map { origin: (l.map.origin.0 - dv.x, l.map.origin.1 - dv.y), ..l.map };
        let ground = Look { s: mapping::chrome_scale(d), ..ctx.theme.paint() };
        draw_workspace(c, &ground, c.bounds());
        let view = Rect::new(0, 0, dv.width, dv.height);
        self.draw_picture(c, &m, view, ctx);
        let one = Look { s: 1, ..ground };
        sizehandles::draw(c, &one, &self.device_handles(&m).0);
        if let Some(drag) = self.sizing {
            let to = m.device_rect(Rect::new(0, 0, drag.size.0, drag.size.1));
            sizehandles::draw_device_outline(c, &ground, to);
        }
    }

    /// With its grid, selection rings and lasso; `view` is in device px.
    fn draw_picture(&self, c: &mut Canvas, m: &Map, view: Rect, ctx: &Ctx) {
        let vis = m.device_rect(self.doc.img.bounds()).intersect(&view);
        if vis.is_empty() {
            return;
        }
        let k = mapping::chrome_scale(m.d);
        // These write their px past the canvas's clip, so what a blink redraws bounds them here.
        let inked = vis.intersect(&c.area());
        match m.zoom.q {
            _ if inked.is_empty() => {}
            1 => self.draw_px(c, m, inked, ctx),
            _ => self.draw_px_smaller(c, m, inked, ctx),
        }
        let paint = Look { s: k, ..ctx.theme.paint() };
        let mut rings: Vec<Rect> = Vec::new();
        rings.extend(self.doc.sel.as_ref().map(|s| s.rect));
        rings.extend(self.doc.dragged_box());
        rings.extend(self.doc.text_box.map(|b| self.text.fit(b)));
        for r in rings {
            draw_picture_marquee(c, &paint, m.device_rect(r).inset(-k));
        }
        if let Some(path) = self.doc.lasso_path() {
            // Each segment repeats the joint it shares with the next; a repeat would break the
            // alternation, and a slow drag's one-pixel segments would all end black.
            let dashes = [Color::rgb(0, 0, 0), Color::rgb(0xFF, 0xFF, 0xFF)];
            let pts = crate::shapes::polyline(path);
            let mut dots: Vec<Rect> =
                (pts.iter()).map(|&(x, y)| m.device_rect(Rect::new(x, y, 1, 1))).collect();
            dots.dedup();
            for (i, &dot) in dots.iter().enumerate() {
                c.fill_rect(dot, dashes[i % 2]);
            }
        }
    }

    /// At 100% and up, with the grid.
    fn draw_px(&self, c: &mut Canvas, m: &Map, vis: Rect, ctx: &Ctx) {
        let (x0, y0) = m.picture_of((vis.x, vis.y));
        let (x1, y1) = m.picture_of((vis.right() - 1, vis.bottom() - 1));
        let r = Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1);
        let shown = self.shown(r, ctx.caret_on);
        let grid = self.kept.grid && m.zoom.p >= GRID_FROM;
        let (p, (ox, oy)) = (m.zoom.p, m.origin);
        let dw = c.width as i32;
        for dy in vis.y..vis.bottom() {
            let iy = (dy - oy).div_euclid(p) - r.y;
            let on_row = grid && (dy - oy).rem_euclid(p) == 0;
            for dx in vis.x..vis.right() {
                let ix = (dx - ox).div_euclid(p) - r.x;
                let px = if on_row || (grid && (dx - ox).rem_euclid(p) == 0) {
                    GRID_INK
                } else {
                    let px = shown.px[(iy * shown.w + ix) as usize];
                    match px >> 24 {
                        0xFF => px,
                        _ => crate::bitmap::over(px, check(m, dx, dy)),
                    }
                };
                if let Some(at) = c.pixels.get_mut((dy * dw + dx) as usize) {
                    *at = px;
                }
            }
        }
    }

    /// Below 100%: each device px is the mean of up to [`SAMPLES`] picture px a side.
    pub(crate) fn draw_px_smaller(&self, c: &mut Canvas, m: &Map, vis: Rect, ctx: &Ctx) {
        let text = (self.text_ink_box()).map(|b| (b, self.shown(b, ctx.caret_on)));
        let at = |x: i32, y: i32| match &text {
            Some((b, t)) if b.contains(x, y) => t.px[((y - b.y) * t.w + x - b.x) as usize],
            _ => self.doc.shown_px(x, y),
        };
        let q = m.zoom.q;
        let n = q.min(SAMPLES);
        let (last_x, last_y) = (self.doc.img.w - 1, self.doc.img.h - 1);
        let dw = c.width as i32;
        for dy in vis.y..vis.bottom() {
            for dx in vis.x..vis.right() {
                let (x, y) = m.picture_of((dx, dy));
                let ground = check(m, dx, dy);
                let mut sum = [0u32; 3];
                for i in 0..n * n {
                    // The first px of each cell is one: it is the px a tool acts on.
                    let in_cell = |i: i32| i * q / n;
                    let (sx, sy) = (x + in_cell(i % n), y + in_cell(i / n));
                    let px = crate::bitmap::over(at(sx.min(last_x), sy.min(last_y)), ground);
                    for (s, shift) in sum.iter_mut().zip([16, 8, 0]) {
                        *s += px >> shift & 0xFF;
                    }
                }
                let n = (n * n) as u32;
                let [r, g, b] = sum.map(|s| (s + n / 2) / n);
                if let Some(at) = c.pixels.get_mut((dy * dw + dx) as usize) {
                    *at = 0xFF << 24 | r << 16 | g << 8 | b;
                }
            }
        }
    }

    fn draw_handles(&self, c: &mut Canvas, l: &Lay, ctx: &Ctx) {
        if self.fraction.is_some() {
            return;
        }
        let m = Map::new(f64::from(c.scale()), self.zoom, l.origin);
        let (lay, k) = self.device_handles(&m);
        let one = ctx.theme.paint();
        c.in_device_px(|d| sizehandles::draw(d, &one, &lay));
        if let Some(drag) = self.sizing {
            let to = m.device_rect(Rect::new(0, 0, drag.size.0, drag.size.1));
            let ring = Look { s: k, ..one };
            c.in_device_px(|d| sizehandles::draw_device_outline(d, &ring, to));
        }
    }

    pub(crate) fn access_main(&self, tree: &mut Tree, ctx: &Ctx) {
        let l = self.lay(ctx);
        let focus = match l.ribbon {
            Some(r) => {
                let rl = self.ribbon_layout(r, ctx);
                reprisekit::controls::ribbon::access(&self.ribbon, &rl, tree, ROOT)
            }
            None => {
                let menus = self.bar.access(&self.bar_layout(ctx), tree, ROOT);
                let tb = self.toolbox(None, ctx);
                let tool = toolbox::access(&tb, &toolbox::layout(&tb, l.tools), tree, ROOT);
                let pal = self.palette(ctx);
                let well = palette::access(&pal, &palette::layout(&pal, l.colors), tree, ROOT);
                menus.unwrap_or(match self.keys_in {
                    KeysIn::Tools | KeysIn::Options => tool,
                    KeysIn::Colors => well,
                })
            }
        };
        sizehandles::access(&self.handles(&l), tree, ROOT);
        if let Some((bar, r)) = self.status(&l, ctx) {
            statusbar::access(&bar, r, ctx.theme.text, tree, ROOT);
        }
        tree.set_focus(focus);
    }
}

/// Under a clear picture px at device px `(dx, dy)`.
fn check(m: &Map, dx: i32, dy: i32) -> u32 {
    let cell = CHECK_CELL * mapping::chrome_scale(m.d);
    let (cx, cy) = ((dx - m.origin.0).div_euclid(cell), (dy - m.origin.1).div_euclid(cell));
    CHECK[(cx + cy).rem_euclid(2) as usize]
}

/// A mask in a 32x12 cell at scale `s`, in the 100% font: the tool box grows it with the text
/// through `s`.
pub(crate) fn zoom_glyph(label: &str, s: i32, ctx: &Ctx) -> Canvas {
    let mut c = Canvas::with_scale(32, 12, s);
    let px = ctx.base_px();
    let text = ctx.text.for_output(s);
    c.in_device_px(|d| {
        let r = Rect::new(0, 0, 32 * s, 12 * s);
        text.draw(
            d,
            r,
            label,
            false,
            Color::rgb(255, 255, 255),
            reprisekit::text::Align::Center,
            px * s as u32,
        );
    });
    c
}
