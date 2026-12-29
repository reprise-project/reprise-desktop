//! The picture and what each tool does to it, in picture pixels. A stroke, shape or selection move
//! is one undo step, from [`Doc::begin`] to [`Doc::commit`].

use crate::bitmap::{Bitmap, TRANSPARENT, over};
use crate::history::{History, Reversible};
use crate::shapes::{self, BoxShape, Brush, Pts, Spray, Tip};
use repriseapp::picture;
use reprisefs::exif::{Fate, Lost};
use reprisefs::icc::Embedded;
use reprisefs::orient::Orient;
use reprisefs::phototext::PhotoText;
use reprisefs::stillfile::Still;
use reprisekit::raster::Rect;

pub type P = (i32, i32);

/// In the order of [`TOOLS`], so a tool's number is its place there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    FreeSelect,
    Select,
    Eraser,
    Fill,
    Picker,
    Magnifier,
    Pencil,
    Brush,
    Airbrush,
    Text,
    Line,
    Curve,
    Rect,
    Polygon,
    Ellipse,
    RoundRect,
}

/// The tool box's order, two to a row.
pub const TOOLS: [Tool; 16] = [
    Tool::FreeSelect,
    Tool::Select,
    Tool::Eraser,
    Tool::Fill,
    Tool::Picker,
    Tool::Magnifier,
    Tool::Pencil,
    Tool::Brush,
    Tool::Airbrush,
    Tool::Text,
    Tool::Line,
    Tool::Curve,
    Tool::Rect,
    Tool::Polygon,
    Tool::Ellipse,
    Tool::RoundRect,
];

impl Tool {
    pub fn selects(self) -> bool {
        matches!(self, Tool::Select | Tool::FreeSelect)
    }
}

/// Which colour a press draws with: the left button the primary, the right the secondary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Primary,
    Secondary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillStyle {
    Outline,
    Both,
    Fill,
}

/// Set in the options well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Line, curve and shape outline width.
    pub width: i32,
    pub brush: Brush,
    pub eraser: i32,
    pub spray: i32,
    pub fill: FillStyle,
    /// A selection covers what is under it in the secondary colour too.
    pub opaque: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            width: 1,
            brush: Brush { tip: Tip::Round, size: 4 },
            eraser: 8,
            spray: 8,
            fill: FillStyle::Outline,
            opaque: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    /// The picture px a side of the pointer's device px, whose first one the position is.
    pub cell: i32,
}

/// A selection: `rect` where it sits now; `mask`, for a free-form one, which of its pixels are
/// in; `float`, once moved, the pixels it carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub rect: Rect,
    pub mask: Option<Vec<bool>>,
    pub float: Option<Bitmap>,
}

impl Selection {
    fn holds(&self, at: P) -> bool {
        if !self.rect.contains(at.0, at.1) {
            return false;
        }
        self.mask.as_ref().is_none_or(|m| {
            m[((at.1 - self.rect.y) * self.rect.width + at.0 - self.rect.x) as usize]
        })
    }

    fn masked(&self, i: usize) -> bool {
        self.mask.as_ref().is_some_and(|m| !m[i])
    }
}

/// Asked of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    Redraw,
    Picked(Ink, u32),
    Magnify(P),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Drag {
    Stroke { last: P, ink: Ink },
    Spray { at: P, ink: Ink },
    Shape { from: P, ink: Ink },
    Marquee { from: P, to: P, cell: i32 },
    Lasso { pts: Pts },
    Move { grab: P },
    TextBox { from: P, to: P, cell: i32 },
}

/// The far corner's `cell` is included whole; one px for a click.
fn boxed(from: P, to: P, cell: i32) -> Rect {
    let r = shapes::span(from, to);
    let more = if from == to { 0 } else { cell - 1 };
    Rect::new(r.x, r.y, r.width + more, r.height + more)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Curve {
    a: P,
    b: P,
    c1: Option<P>,
    ink: Ink,
}

/// What the opened file says about the picture, besides [`Doc::text`], that a save may lose.
#[derive(Clone, Copy, Debug)]
pub struct Untold {
    pub exif: Fate,
    /// It states a color that [`Doc::profile`] leaves out.
    pub profile: bool,
    /// It holds more frames than the one shown.
    pub animated: bool,
    /// It is a PNG of 16 bits a channel.
    pub deep: bool,
}

/// What a save over the opened file loses ([`Doc::untold_loss`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Loss {
    pub said: Lost,
    pub frames: bool,
    pub depth: bool,
}

#[derive(Debug)]
pub struct Doc {
    pub img: Bitmap,
    /// The opened file's Exif TIFF, without what can hold a picture.
    pub exif: Option<Vec<u8>>,
    /// What that file says in words.
    pub text: PhotoText,
    /// What a save over that file loses; None once the person was told.
    pub untold: Option<Untold>,
    /// The opened file's color profile, which what is drawn or pasted takes on.
    pub profile: Embedded,
    /// The opened file's resolution.
    pub dpi: Option<u32>,
    pub hist: History,
    pub primary: u32,
    pub secondary: u32,
    pub opts: Options,
    pub sel: Option<Selection>,
    /// The text box being typed into, in picture coordinates.
    pub text_box: Option<Rect>,
    /// The picture is not the opened or saved one. [`Doc::file_changed`] sets it for a file that
    /// was written with something else.
    pub dirty: bool,
    /// The [`History::at`] of the picture that the file holds, noted when a change leaves it.
    saved: Option<u64>,
    /// Counts edits, undos and redos, so a caller can tell that the picture changed.
    edits: u64,
    base: Option<Bitmap>,
    /// Outside this rect the picture equals `base`, as the last preview left it; None when unknown.
    preview: Option<Rect>,
    /// Where the floating selection was picked up and the secondary colour then; while both hold,
    /// laying it down changes nothing.
    lifted_from: Option<(Rect, u32)>,
    drag: Option<Drag>,
    poly: Vec<P>,
    poly_ink: Ink,
    curve: Option<Curve>,
    spray: Spray,
}

/// Pixels this close to the polygon's first corner close it.
const CLOSE_PX: i32 = 3;

impl Doc {
    /// What a save coded `how` over the opened file loses, until the person was told.
    pub fn untold_loss(&self, how: &Still) -> Option<Loss> {
        let untold = self.untold?;
        let loss = Loss {
            said: Lost {
                profile: untold.profile || self.profile.lost_in(how),
                exif: untold.exif.lost_in(how),
                text: self.text.lost_in(how),
            },
            frames: untold.animated,
            depth: untold.deep,
        };
        (loss != Loss::default()).then_some(loss)
    }

    pub fn new(img: Bitmap) -> Doc {
        Doc {
            img,
            exif: None,
            text: PhotoText::default(),
            untold: None,
            profile: Embedded::None,
            dpi: None,
            hist: History::default(),
            primary: crate::bitmap::BLACK,
            secondary: crate::bitmap::WHITE,
            opts: Options::default(),
            sel: None,
            text_box: None,
            dirty: false,
            saved: None,
            edits: 0,
            base: None,
            preview: None,
            lifted_from: None,
            drag: None,
            poly: Vec::new(),
            poly_ink: Ink::Primary,
            curve: None,
            spray: Spray(0x2545_F491),
        }
    }

    fn color(&self, ink: Ink) -> u32 {
        match ink {
            Ink::Primary => self.primary,
            Ink::Secondary => self.secondary,
        }
    }

    fn other(&self, ink: Ink) -> u32 {
        match ink {
            Ink::Primary => self.secondary,
            Ink::Secondary => self.primary,
        }
    }

    /// Keeps the picture as it is now for the step that starts.
    pub fn begin(&mut self) {
        self.lifted_from = None;
        self.preview = None;
        if self.base.is_none() {
            self.base = Some(self.img.clone());
        }
    }

    /// The step's picture changes only through `plot_preview`.
    fn begin_preview(&mut self) {
        let fresh = self.base.is_none();
        self.begin();
        if fresh {
            self.preview = Some(Rect::default());
        }
    }

    /// Ends the running step, recording it when it changed anything.
    pub fn commit(&mut self) {
        self.commit_by(None);
    }

    /// As [`Doc::commit`], with [`History::record`]'s `by`.
    fn commit_by(&mut self, by: Option<Reversible>) {
        self.preview = None;
        let was = self.hist.at();
        if let Some(b) = self.base.take()
            && self.hist.record(b, &self.img, by)
        {
            self.changed(was);
        }
    }

    /// `was`: [`History::at`] before the change.
    fn changed(&mut self, was: u64) {
        if !self.dirty {
            self.saved = Some(was);
        }
        self.dirty = self.saved != Some(self.hist.at());
        self.edits += 1;
    }

    /// No undo or redo leads to what the file holds.
    pub fn file_changed(&mut self) {
        self.dirty = true;
        self.saved = None;
    }

    pub fn edits(&self) -> u64 {
        self.edits
    }

    fn restore(&mut self) {
        self.preview = None;
        if let Some(b) = &self.base {
            self.img.clone_from(b);
        }
    }

    /// Copies back only the preview's rect when that is known, else the whole picture.
    fn unpreview(&mut self) {
        match (self.preview.take(), &self.base) {
            (Some(r), Some(b)) if (b.w, b.h) == (self.img.w, self.img.h) => {
                let r = r.intersect(&self.img.bounds());
                for y in r.y..r.bottom() {
                    let i = (y * self.img.w + r.x) as usize;
                    let row = i..i + r.width as usize;
                    self.img.px[row.clone()].copy_from_slice(&b.px[row]);
                }
            }
            _ => self.restore(),
        }
        self.preview = Some(Rect::default());
    }

    /// Grows the preview's rect.
    fn plot_preview(&mut self, pts: &[P], c: u32) {
        self.img.plot(pts, c);
        let Some(r) = self.preview else {
            return;
        };
        let b = self.img.bounds();
        let mut on = pts.iter().filter(|p| b.contains(p.0, p.1));
        let Some(&(x, y)) = on.next() else {
            return;
        };
        let (x0, y0, x1, y1) = on.fold((x, y, x, y), |(x0, y0, x1, y1), &(x, y)| {
            (x0.min(x), y0.min(y), x1.max(x), y1.max(y))
        });
        self.preview = Some(r.join(&Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1)));
    }

    /// One step; the selection is dropped first.
    pub fn replace(&mut self, img: Bitmap) {
        self.finish();
        self.begin();
        self.img = img;
        self.commit();
    }

    /// One step; the selection is dropped first.
    pub fn turn(&mut self, by: Orient) {
        self.finish();
        self.begin();
        let by = Reversible::Turn(by);
        self.img = by.of(&self.img);
        self.commit_by(Some(by));
    }

    /// `double`: it pairs with the press before it.
    pub fn press(&mut self, tool: Tool, at: P, ink: Ink, m: Mods, double: bool) -> Effect {
        if !tool.selects() {
            self.drop_selection();
        }
        if tool != Tool::Polygon && !self.poly.is_empty() {
            self.close_polygon();
        }
        if tool != Tool::Curve && self.curve.is_some() {
            self.curve = None;
            self.commit();
        }
        match tool {
            Tool::Select | Tool::FreeSelect => {
                if self.sel.as_ref().is_some_and(|s| s.holds(at)) {
                    self.lift(m.ctrl);
                    let r = self.sel.as_ref().map_or(Rect::default(), |s| s.rect);
                    self.drag = Some(Drag::Move { grab: (at.0 - r.x, at.1 - r.y) });
                } else {
                    self.drop_selection();
                    self.drag = Some(if tool == Tool::Select {
                        Drag::Marquee { from: at, to: at, cell: m.cell }
                    } else {
                        Drag::Lasso { pts: vec![at] }
                    });
                }
                Effect::Redraw
            }
            Tool::Text => {
                self.drag = Some(Drag::TextBox { from: at, to: at, cell: m.cell });
                Effect::Redraw
            }
            Tool::Picker => match self.img.get(at.0, at.1) {
                Some(c) => Effect::Picked(ink, 0xFF00_0000 | c),
                None => Effect::None,
            },
            Tool::Magnifier => Effect::Magnify(at),
            Tool::Fill => {
                self.begin();
                let c = self.color(ink);
                self.img.flood(at.0, at.1, c);
                self.commit();
                Effect::Redraw
            }
            Tool::Pencil | Tool::Brush | Tool::Eraser => {
                self.begin();
                self.stroke(tool, &[at], ink);
                self.drag = Some(Drag::Stroke { last: at, ink });
                Effect::Redraw
            }
            Tool::Airbrush => {
                self.begin();
                self.drag = Some(Drag::Spray { at, ink });
                self.spray_at(at, ink);
                Effect::Redraw
            }
            Tool::Line | Tool::Rect | Tool::Ellipse | Tool::RoundRect => {
                self.begin_preview();
                self.drag = Some(Drag::Shape { from: at, ink });
                self.shape(tool, at, at, ink, m);
                Effect::Redraw
            }
            Tool::Curve => {
                match self.curve {
                    None => {
                        self.begin_preview();
                        self.drag = Some(Drag::Shape { from: at, ink });
                        self.shape(tool, at, at, ink, m);
                    }
                    Some(c) => {
                        self.drag = Some(Drag::Shape { from: at, ink: c.ink });
                        self.bend(at);
                    }
                }
                Effect::Redraw
            }
            Tool::Polygon => {
                if self.poly.is_empty() {
                    self.begin_preview();
                    self.poly = vec![at, at];
                    self.poly_ink = ink;
                } else {
                    let first = self.poly[0];
                    let near =
                        (at.0 - first.0).abs() <= CLOSE_PX && (at.1 - first.1).abs() <= CLOSE_PX;
                    if double || near {
                        self.close_polygon();
                        return Effect::Redraw;
                    }
                    self.poly.push(at);
                }
                self.drag = Some(Drag::Shape { from: at, ink: self.poly_ink });
                self.draw_polyline();
                Effect::Redraw
            }
        }
    }

    pub fn motion(&mut self, tool: Tool, at: P, m: Mods) -> Effect {
        let Some(mut drag) = self.drag.take() else {
            return Effect::None;
        };
        match &mut drag {
            Drag::Stroke { last, ink } => {
                let path = shapes::line(std::mem::replace(last, at), at);
                self.stroke(tool, &path, *ink);
            }
            Drag::Spray { at: to, ink } => {
                *to = at;
                self.spray_at(at, *ink);
            }
            Drag::Shape { from, ink } => match tool {
                Tool::Curve if self.curve.is_some() => self.bend(at),
                Tool::Polygon => {
                    let to = if m.shift && self.poly.len() >= 2 {
                        shapes::snapped(self.poly[self.poly.len() - 2], at)
                    } else {
                        at
                    };
                    if let Some(last) = self.poly.last_mut() {
                        *last = to;
                    }
                    self.draw_polyline();
                }
                _ => self.shape(tool, *from, at, *ink, m),
            },
            Drag::Marquee { to, cell, .. } | Drag::TextBox { to, cell, .. } => {
                (*to, *cell) = (at, m.cell);
            }
            Drag::Lasso { pts } => {
                if pts.last() != Some(&at) {
                    pts.push(at);
                }
            }
            Drag::Move { grab } => {
                if let Some(s) = &mut self.sel {
                    s.rect.x = at.0 - grab.0;
                    s.rect.y = at.1 - grab.1;
                }
            }
        }
        self.drag = Some(drag);
        Effect::Redraw
    }

    pub fn release(&mut self, tool: Tool, at: P, m: Mods) -> Effect {
        let fx = self.motion(tool, at, m);
        let Some(drag) = self.drag.take() else {
            return fx;
        };
        match drag {
            Drag::Stroke { .. } | Drag::Spray { .. } => self.commit(),
            Drag::Shape { from, ink } => match tool {
                Tool::Curve => match &mut self.curve {
                    None => self.curve = Some(Curve { a: from, b: at, c1: None, ink }),
                    Some(c) if c.c1.is_none() => c.c1 = Some(at),
                    Some(_) => {
                        self.curve = None;
                        self.commit();
                    }
                },
                Tool::Polygon => {}
                _ => self.commit(),
            },
            Drag::Marquee { from, to, cell } => {
                let r = boxed(from, to, cell).intersect(&self.img.bounds());
                if from != to && !r.is_empty() {
                    self.sel = Some(Selection { rect: r, mask: None, float: None });
                }
            }
            Drag::Lasso { pts } => self.lasso(&pts),
            Drag::TextBox { from, to, cell } => {
                let r = boxed(from, to, cell).intersect(&self.img.bounds());
                if !r.is_empty() {
                    self.text_box = Some(r);
                }
            }
            Drag::Move { .. } => {}
        }
        Effect::Redraw
    }

    /// A step of the airbrush held still.
    pub fn tick(&mut self) {
        if let Some(Drag::Spray { at, ink }) = self.drag {
            self.spray_at(at, ink);
        }
    }

    pub fn spraying(&self) -> bool {
        matches!(self.drag, Some(Drag::Spray { .. }))
    }

    /// The marquee or text box being dragged out.
    pub fn dragged_box(&self) -> Option<Rect> {
        match &self.drag {
            Some(Drag::Marquee { from, to, cell } | Drag::TextBox { from, to, cell }) => {
                Some(boxed(*from, *to, *cell))
            }
            _ => None,
        }
    }

    /// Around all that the drag last drew or shows on the picture: with the same from before, all
    /// that a [`Doc::motion`] or a [`Doc::tick`] changed.
    pub fn marks(&self) -> Option<Rect> {
        let around = |at: P, by: i32| Rect::new(at.0, at.1, 1, 1).inset(-by);
        let tip = self.opts.brush.size.max(self.opts.eraser);
        Some(match self.drag.as_ref()? {
            Drag::Stroke { last, .. } => around(*last, tip),
            Drag::Spray { at, .. } => around(*at, self.opts.spray),
            Drag::Shape { .. } => self.preview.unwrap_or(self.img.bounds()),
            Drag::Marquee { from, to, cell } | Drag::TextBox { from, to, cell } => {
                boxed(*from, *to, *cell)
            }
            Drag::Lasso { pts } => around(*pts.last()?, 0),
            Drag::Move { .. } => self.sel.as_ref()?.rect,
        })
    }

    pub fn lasso_path(&self) -> Option<&[P]> {
        match &self.drag {
            Some(Drag::Lasso { pts }) => Some(pts),
            _ => None,
        }
    }

    /// An unrecorded step is open: a selection moved from where it was picked up, or a shape, curve
    /// or polygon being drawn.
    pub fn in_step(&self) -> bool {
        self.base.is_some() && !self.unmoved()
    }

    /// The floating selection lies where it was picked up, under the same secondary colour.
    fn unmoved(&self) -> bool {
        self.lifted_from.is_some()
            && self.lifted_from == self.sel.as_ref().map(|s| (s.rect, self.secondary))
    }

    /// A curve or polygon is waiting for more points.
    pub fn pending(&self) -> bool {
        self.curve.is_some() || !self.poly.is_empty()
    }

    /// Closes a polygon, keeps a curve and a stroke cut short as drawn, drops the selection.
    pub fn finish(&mut self) {
        if !self.poly.is_empty() {
            self.close_polygon();
        }
        if self.curve.take().is_some() {
            self.commit();
        }
        let drawn = matches!(
            self.drag.take(),
            Some(Drag::Stroke { .. } | Drag::Spray { .. } | Drag::Shape { .. })
        );
        if drawn {
            self.commit();
        }
        self.drop_selection();
    }

    /// Takes back a shape or curve in progress; drops a selection where it is.
    pub fn cancel(&mut self) {
        if self.drag.is_some() || self.pending() {
            self.drag = None;
            self.poly.clear();
            self.curve = None;
            if self.sel.as_ref().is_none_or(|s| s.float.is_none()) {
                self.restore();
                self.base = None;
            }
        }
        self.drop_selection();
        self.text_box = None;
    }

    fn stroke(&mut self, tool: Tool, path: &[P], ink: Ink) {
        match tool {
            Tool::Pencil => {
                let c = self.color(ink);
                self.img.plot(path, c);
            }
            Tool::Brush => {
                let c = self.color(ink);
                self.img.plot(&shapes::stamp(path, self.opts.brush), c);
            }
            _ => {
                let pts = shapes::stamp(path, Brush::square(self.opts.eraser));
                let (from, to) = (self.primary, self.secondary);
                for (x, y) in pts {
                    match ink {
                        Ink::Primary => self.img.set(x, y, to),
                        Ink::Secondary if self.img.get(x, y) == Some(from) => {
                            self.img.set(x, y, to)
                        }
                        Ink::Secondary => {}
                    }
                }
            }
        }
    }

    fn spray_at(&mut self, at: P, ink: Ink) {
        let r = self.opts.spray;
        let pts = self.spray.burst(at, r, (r as usize * 3 / 2).max(4));
        let c = self.color(ink);
        self.img.plot(&pts, c);
    }

    fn shape(&mut self, tool: Tool, from: P, to: P, ink: Ink, m: Mods) {
        self.unpreview();
        let (line, fill) = (self.color(ink), self.other(ink));
        let w = self.opts.width;
        let to = match tool {
            Tool::Line | Tool::Curve if m.shift => shapes::snapped(from, to),
            Tool::Line | Tool::Curve => to,
            _ if m.shift => shapes::squared(from, to),
            _ => to,
        };
        let kind = match tool {
            Tool::Ellipse => BoxShape::Ellipse,
            Tool::RoundRect => BoxShape::RoundRect,
            Tool::Rect => BoxShape::Rect,
            _ => {
                self.plot_preview(&shapes::stamp(&shapes::line(from, to), Brush::square(w)), line);
                return;
            }
        };
        let r = shapes::span(from, to);
        match self.opts.fill {
            FillStyle::Outline => self.plot_preview(&shapes::outline(kind, r, w), line),
            FillStyle::Both => {
                self.plot_preview(&shapes::interior(kind, r, w), fill);
                self.plot_preview(&shapes::outline(kind, r, w), line);
            }
            FillStyle::Fill => self.plot_preview(&shapes::interior(kind, r, 0), line),
        }
    }

    fn bend(&mut self, at: P) {
        let Some(c) = self.curve else {
            return;
        };
        self.unpreview();
        let (c1, c2) = match c.c1 {
            None => (at, at),
            Some(c1) => (c1, at),
        };
        let pts = shapes::stamp(&shapes::curve(c.a, c1, c2, c.b), Brush::square(self.opts.width));
        let ink = self.color(c.ink);
        self.plot_preview(&pts, ink);
    }

    fn draw_polyline(&mut self) {
        self.unpreview();
        let pts = shapes::stamp(&shapes::polyline(&self.poly), Brush::square(self.opts.width));
        let c = self.color(self.poly_ink);
        self.plot_preview(&pts, c);
    }

    fn close_polygon(&mut self) {
        let mut corners = std::mem::take(&mut self.poly);
        corners.dedup();
        self.unpreview();
        let (line, fill) = (self.color(self.poly_ink), self.other(self.poly_ink));
        let w = self.opts.width;
        let inner = shapes::polygon_fill(&corners);
        let ring = shapes::polygon_outline(&corners, w);
        match self.opts.fill {
            FillStyle::Outline => self.img.plot(&ring, line),
            FillStyle::Both => {
                self.img.plot(&inner, fill);
                self.img.plot(&ring, line);
            }
            FillStyle::Fill => {
                self.img.plot(&inner, line);
            }
        }
        self.drag = None;
        self.commit();
    }

    fn lasso(&mut self, pts: &[P]) {
        let inside = shapes::polygon_fill(pts);
        let b = self.img.bounds();
        let inside: Pts = inside.into_iter().filter(|p| b.contains(p.0, p.1)).collect();
        let Some(x0) = inside.iter().map(|p| p.0).min() else {
            return;
        };
        let x1 = inside.iter().map(|p| p.0).max().unwrap_or(x0);
        let y0 = inside.iter().map(|p| p.1).min().unwrap_or(0);
        let y1 = inside.iter().map(|p| p.1).max().unwrap_or(y0);
        let r = Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1);
        let mut mask = vec![false; (r.width * r.height) as usize];
        for (x, y) in inside {
            mask[((y - r.y) * r.width + x - r.x) as usize] = true;
        }
        self.sel = Some(Selection { rect: r, mask: Some(mask), float: None });
    }

    /// Picks the selection's pixels up; `keep` leaves a copy. Else the place takes the secondary
    /// colour, or turns clear when any of them is not opaque.
    fn lift(&mut self, keep: bool) {
        let secondary = self.secondary;
        let opaque = self.opts.opaque;
        let Some(s) = self.sel.as_mut() else {
            return;
        };
        if let Some(f) = &s.float {
            if keep {
                let at = (s.rect.x, s.rect.y);
                stamp_float(&mut self.img, at, s, f, secondary, opaque);
                self.lifted_from = None;
            }
            return;
        }
        if self.base.is_none() {
            self.base = Some(self.img.clone());
            self.lifted_from = Some((s.rect, secondary));
        }
        let float = self.img.copy(s.rect, secondary);
        let clear = (float.px.iter().enumerate()).any(|(i, p)| !s.masked(i) && p >> 24 != 0xFF);
        let hole = if clear { TRANSPARENT } else { secondary };
        if !keep {
            for y in 0..s.rect.height {
                for x in 0..s.rect.width {
                    if !s.masked((y * s.rect.width + x) as usize) {
                        self.img.set(s.rect.x + x, s.rect.y + y, hole);
                    }
                }
            }
        }
        s.float = Some(float);
    }

    /// Ends its step; one not moved since its pick-up puts the picture back as it was.
    pub fn drop_selection(&mut self) {
        let unmoved = self.unmoved();
        if let Some(s) = self.sel.take()
            && let Some(f) = &s.float
        {
            if unmoved {
                self.restore();
            } else {
                let at = (s.rect.x, s.rect.y);
                stamp_float(&mut self.img, at, &s, f, self.secondary, self.opts.opaque);
            }
            self.commit();
        }
    }

    /// For Copy To and the clipboard; masked-out pixels are clear.
    pub fn selected(&self) -> Option<Bitmap> {
        self.selected_on(TRANSPARENT)
    }

    /// `outside` fills the masked-out pixels.
    fn selected_on(&self, outside: u32) -> Option<Bitmap> {
        let s = self.sel.as_ref()?;
        let mut out = match &s.float {
            Some(f) => f.clone(),
            None => self.img.copy(s.rect, self.secondary),
        };
        for (i, p) in out.px.iter_mut().enumerate() {
            if s.masked(i) {
                *p = outside;
            }
        }
        Some(out)
    }

    /// As [`Doc::finish`], but the selection stays, laid down, for an effect to work on.
    pub fn settle(&mut self) {
        let kept = self.sel.as_ref().map(|s| Selection {
            rect: s.rect,
            mask: s.mask.clone(),
            float: None,
        });
        self.finish();
        self.sel = kept;
    }

    /// Opens a step if none is open. The selection's bounds, else the whole picture, with the
    /// pixels as the step began.
    pub fn effect_source(&mut self) -> (Rect, Bitmap) {
        self.settle();
        self.begin();
        let src = self.base.as_ref().unwrap_or(&self.img);
        let b = src.bounds();
        let r = self.sel.as_ref().map_or(b, |s| s.rect.intersect(&b));
        let r = if r.width > 0 && r.height > 0 { r } else { Rect::new(0, 0, 0, 0) };
        (r, src.copy(r, self.secondary))
    }

    /// Lays `out`, an effect's result for [`Doc::effect_source`]'s `r`, on the picture where the
    /// selection holds.
    pub fn lay(&mut self, r: Rect, out: &Bitmap) {
        let sel = &self.sel;
        for y in 0..r.height.min(out.h) {
            for x in 0..r.width.min(out.w) {
                let (px, py) = (r.x + x, r.y + y);
                let held = sel.as_ref().is_none_or(|s| {
                    !s.masked(((py - s.rect.y) * s.rect.width + px - s.rect.x) as usize)
                });
                if held {
                    self.img.set(px, py, out.px[(y * out.w + x) as usize]);
                }
            }
        }
    }

    /// Ends the step that laid `e` on `r`.
    pub fn commit_effect(&mut self, r: Rect, e: picture::Effect) {
        let whole = r == self.img.bounds() && self.sel.as_ref().is_none_or(|s| s.mask.is_none());
        self.commit_by((whole && e == picture::Effect::Invert).then_some(Reversible::Invert));
    }

    /// Ends the open step with the picture as it began.
    pub fn take_back(&mut self) {
        self.restore();
        self.base = None;
    }

    /// To the secondary colour, as one step.
    pub fn delete_selection(&mut self) {
        let Some(s) = self.sel.take() else {
            return;
        };
        self.begin();
        if s.float.is_none() {
            for y in 0..s.rect.height {
                for x in 0..s.rect.width {
                    if !s.masked((y * s.rect.width + x) as usize) {
                        self.img.set(s.rect.x + x, s.rect.y + y, self.secondary);
                    }
                }
            }
        }
        self.commit();
    }

    /// The picture's size once it holds `pic` at `at`.
    pub fn pasted_size(&self, pic: &Bitmap, at: P) -> (i32, i32) {
        (self.img.w.max(at.0 + pic.w), self.img.h.max(at.1 + pic.h))
    }

    /// As a selection at `at`, ready to move; the picture grows to hold it.
    pub fn paste(&mut self, pic: Bitmap, at: P) {
        self.finish();
        self.begin();
        let (w, h) = self.pasted_size(&pic, at);
        if (w, h) != (self.img.w, self.img.h) {
            self.img = self.img.with_size(w, h, self.secondary);
        }
        self.sel = Some(Selection {
            rect: Rect::new(at.0, at.1, pic.w, pic.h),
            mask: None,
            float: Some(pic),
        });
    }

    pub fn select_all(&mut self) {
        self.finish();
        self.sel = Some(Selection { rect: self.img.bounds(), mask: None, float: None });
    }

    pub fn crop(&mut self) {
        let Some(pic) = self.selected_on(self.secondary) else {
            return;
        };
        self.replace(pic);
    }

    /// A step still in progress is recorded first, so it is the one taken back and Redo brings it
    /// back; one that changed nothing just ends, leaving the step before it alone.
    pub fn undo(&mut self) -> bool {
        let open = self.base.is_some() || self.pending();
        let edits = self.edits;
        self.finish();
        self.commit();
        if open && self.edits == edits {
            return true;
        }
        let was = self.hist.at();
        let done = self.hist.undo(&mut self.img);
        if done {
            self.changed(was);
        }
        done
    }

    pub fn redo(&mut self) -> bool {
        self.finish();
        let was = self.hist.at();
        let done = self.hist.redo(&mut self.img);
        if done {
            self.changed(was);
        }
        done
    }

    /// As [`Doc::composite`] shows it; `(x, y)` is on the picture.
    pub fn shown_px(&self, x: i32, y: i32) -> u32 {
        let px = self.img.px[(y * self.img.w + x) as usize];
        let Some((s, f)) = (self.sel.as_ref()).and_then(|s| Some((s, s.float.as_ref()?))) else {
            return px;
        };
        if !s.rect.contains(x, y) {
            return px;
        }
        let i = ((y - s.rect.y) * f.w + x - s.rect.x) as usize;
        match f.px.get(i) {
            Some(&c) if !floats_out(s, i, c, self.secondary, self.opts.opaque) => over(c, px),
            _ => px,
        }
    }

    /// The picture as shown over `r`: with a moved selection laid on it.
    pub fn composite(&self, r: Rect) -> Bitmap {
        let mut out = self.img.copy(r, 0xFF80_8080);
        if let Some(s) = &self.sel
            && let Some(f) = &s.float
        {
            let at = (s.rect.x - r.x, s.rect.y - r.y);
            stamp_float(&mut out, at, s, f, self.secondary, self.opts.opaque);
        }
        out
    }

    /// `cover` is one byte per pixel of `r`. In the primary colour, over the secondary one when
    /// `opaque`, as one step.
    pub fn ink_text(&mut self, r: Rect, cover: &[u8], opaque: bool) {
        self.begin();
        if opaque {
            self.img.fill_rect(r, self.secondary);
        }
        blend_cover(&mut self.img, r, cover, self.primary);
        self.commit();
        self.text_box = None;
    }
}

/// `cover`, one byte per pixel of `r`, is `ink`'s alpha.
pub fn blend_cover(img: &mut Bitmap, r: Rect, cover: &[u8], ink: u32) {
    for y in 0..r.height {
        for x in 0..r.width {
            let a = u32::from(cover[(y * r.width + x) as usize]);
            img.blend(r.x + x, r.y + y, a << 24 | ink & 0xFF_FFFF);
        }
    }
}

/// `s`'s float with its top-left at `at`. A transparent selection also leaves out its
/// secondary-coloured pixels.
fn stamp_float(img: &mut Bitmap, at: P, s: &Selection, f: &Bitmap, secondary: u32, opaque: bool) {
    img.lay_over(at.0, at.1, f, |i, c| floats_out(s, i, c, secondary, opaque));
}

/// Whether px `i` of `s`'s float, coloured `c`, is left out of the picture under it.
fn floats_out(s: &Selection, i: usize, c: u32, secondary: u32, opaque: bool) -> bool {
    s.masked(i) || (!opaque && c == secondary)
}

#[cfg(test)]
mod tests;
