//! Image > Crop: a frame on the picture shown and a bar over it with Crop, Cancel and the shapes
//! the frame can keep. Crop opens Save As for what the frame holds; the frame stays until that is
//! saved, Esc or Cancel takes it off, or another picture shows.

use super::*;
use crate::save::Shown;
use repriseapp::{KeyInput, PointerInput};
use reprisekit::access::ROOT;
use reprisekit::access::accesskit::NodeId;
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::cropframe::{self, Aspect, CropFrame};
use reprisekit::controls::form::{self, CANCEL, Form, Item, button_need};
use reprisekit::controls::imageview::{Layout, device};
use reprisekit::keycap::shown_chord;
use reprisekit::kit_tr;
use reprisekit::pointer::Shape;
use reprisekit::textedit::keysym;

const CROP: &str = "crop";
const SIZE: &str = "size";
const SHAPE: &str = "shape";
const SHAPES: [(&str, Aspect); 6] = [
    ("free", Aspect::Free),
    ("square", Aspect::Square),
    ("3:2", Aspect::ThreeTwo),
    ("4:3", Aspect::FourThree),
    ("4:5", Aspect::FourFive),
    ("16:9", Aspect::SixteenNine),
];

const MARGIN: i32 = 8;
const BAR_H: i32 = BUTTON_H + 2 * MARGIN;
/// What each row under the first adds to the bar.
const ROW_H: i32 = 24;
const LABEL_H: i32 = 13;
/// After the size and each shape.
const SHAPE_GAP: i32 = 12;
/// The longest side the bar has room for in the frame's size.
const WIDEST: &str = "99999";
/// Device px a tick scrolls the picture at most while a drag rests past the box.
const SCROLL_STEP: i32 = 24;

pub(crate) struct Crop {
    pub(crate) frame: CropFrame,
    pub(crate) bar: Form,
    needs: Needs,
    /// The pointer during a drag of the frame, logical px.
    at: (i32, i32),
}

/// How much of a row the bar's parts take, the gap after each with it, 100% px.
struct Needs {
    /// The buttons, from the window's left edge on.
    buttons: i32,
    size: i32,
    /// The shapes' label, then the shapes.
    shapes: Vec<(&'static str, i32)>,
}

impl Needs {
    /// The row and x of the size and the shapes on a bar `w` 100% px wide: beside the buttons
    /// where all fit, else the shapes from the next row on, wrapped under the first of them.
    fn spots(&self, w: i32) -> Vec<(&'static str, (i32, i32))> {
        let all: i32 = self.shapes.iter().map(|s| s.1).sum();
        let one = self.buttons + all + self.size <= w;
        let mut spots = Vec::with_capacity(self.shapes.len() + 1);
        let (mut row, mut x) = (0, self.buttons);
        if !one {
            if x + self.size > w {
                (row, x) = (1, MARGIN);
            }
            spots.push((SIZE, (row, x)));
            (row, x) = (row + 1, MARGIN);
        }
        let first = x + self.shapes[0].1;
        for &(id, need) in &self.shapes {
            if x + need > w && x > first {
                (row, x) = (row + 1, first);
            }
            spots.push((id, (row, x)));
            x += need;
        }
        if one {
            spots.push((SIZE, (row, x)));
        }
        spots
    }
}

fn bar(shape: Aspect, ctx: &Ctx) -> (Form, Needs) {
    let u = ctx.theme.text;
    let px = ctx.theme.fonts.size_px;
    let mut x = MARGIN;
    let mut items = Vec::new();
    for (id, label) in [(CROP, tr!("crop-button")), (CANCEL, kit_tr!("cancel"))] {
        let w = button_need(&ctx.text, &label, px, u).max(BUTTON_W);
        let r = Rect::new(x, MARGIN, w, BUTTON_H);
        items.push(Item::button(id, r, &label, true, id == CROP));
        x += w + 6;
    }
    let buttons = x + 6;
    let need = |label: &str| {
        let (shown, _) = reprisekit::text::split_mnemonic(label);
        u.design(ctx.text.measure(&shown, false, px))
    };
    let widest = tr!("dimensions", width = WIDEST, height = WIDEST);
    let size = need(&widest);
    items.push(Item::label(SIZE, Rect::new(0, 0, size, LABEL_H), ""));
    let label = tr!("crop-shape");
    let w = need(&label);
    items.push(Item::label(SHAPE, Rect::new(0, 0, w, LABEL_H), &label));
    let mut shapes = vec![(SHAPE, w + SHAPE_GAP)];
    let labels = [
        tr!("crop-free"),
        tr!("crop-square"),
        tr!("crop-three-two"),
        tr!("crop-four-three"),
        tr!("crop-four-five"),
        tr!("crop-sixteen-nine"),
    ];
    let mark = u.design(ctx.theme.controls().radio_label);
    for ((id, aspect), label) in SHAPES.into_iter().zip(labels) {
        items.push(Item::radio(id, 0, 0, &label, SHAPE).checked(aspect == shape));
        shapes.push((id, mark + need(&label) + SHAPE_GAP));
    }
    let needs = Needs { buttons, size: size + SHAPE_GAP, shapes };
    (Form::new(items), needs)
}

impl Crop {
    fn place(&mut self, w: i32) {
        for (id, (row, x)) in self.needs.spots(w) {
            if let Some(it) = self.bar.item_mut(id) {
                let y = MARGIN + row * ROW_H + (BUTTON_H - it.rect.height) / 2;
                (it.rect.x, it.rect.y) = (x, y);
            }
        }
    }

    /// In 100% px, as `w` is.
    fn bar_h(&self, w: i32) -> i32 {
        let rows = self.needs.spots(w).iter().map(|s| s.1.0).max();
        BAR_H + rows.unwrap_or(0) * ROW_H
    }
}

/// Logical `(x, y)` in the layout's device px.
fn at_device((x, y): (i32, i32), lay: &Layout) -> (i32, i32) {
    (device(x, lay.d), device(y, lay.d))
}

impl Viewer {
    /// Leaves full screen, which has no room for the bar.
    pub(crate) fn start_crop(&mut self, ctx: &Ctx) -> Reply {
        if self.picture.is_none() {
            return Reply::none();
        }
        self.focus_pane(strip::Pane::Picture, false, ctx);
        self.view.release();
        let (bar, needs) = bar(self.crop_shape, ctx);
        let mut frame = CropFrame::new(self.view.shown_size());
        frame.keep(self.crop_shape);
        self.crop = Some(Crop { frame, bar, needs, at: (0, 0) });
        self.note =
            Some(tr!("crop-hint", enter = shown_chord("Enter"), escape = shown_chord("Esc")));
        if self.full { self.full_screen(false) } else { Reply::redraw() }
    }

    pub(crate) fn end_crop(&mut self) -> Reply {
        self.crop = None;
        self.note = None;
        Reply::redraw()
    }

    /// The whole picture while the frame holds all of it.
    pub(crate) fn save_crop(&mut self) {
        let Some(k) = &self.crop else {
            return;
        };
        let rect = (!k.frame.whole()).then(|| k.frame.rect());
        let from: Option<Shown> = self.shown().map(|from| match rect {
            Some(r) => from.cropped(r),
            None => from,
        });
        if let Some(from) = from {
            self.saveas_of(from);
        }
    }

    /// Nothing while the frame holds the whole picture.
    fn apply_crop(&mut self) -> Reply {
        match &self.crop {
            Some(k) if !k.frame.whole() && !k.frame.dragging() => {
                self.save_crop();
                Reply::redraw_all()
            }
            _ => Reply::none(),
        }
    }

    fn crop_layout(&self, lay: &Layout) -> Option<cropframe::Layout> {
        let k = self.crop.as_ref()?;
        let origin = self.view.origin(lay);
        let view = lay.device_view();
        Some(cropframe::layout(&k.frame, view, origin, lay.scale, lay.d))
    }

    /// 0 without a crop.
    pub(crate) fn crop_bar_h(&self, ctx: &Ctx) -> i32 {
        let u = ctx.theme.text;
        match &self.crop {
            Some(k) => u.len(k.bar_h(u.design(self.client(ctx).width))),
            None => 0,
        }
    }

    fn crop_bar_rect(&self, ctx: &Ctx) -> Rect {
        let (r, h) = (self.box_rect(ctx), self.crop_bar_h(ctx));
        Rect::new(r.x, r.y - h, r.width, h)
    }

    fn sync_crop_bar(&mut self, ctx: &Ctx) {
        let r = self.crop_bar_rect(ctx);
        let Some(k) = &mut self.crop else {
            return;
        };
        let f = k.frame.rect();
        k.place(ctx.theme.text.design(r.width));
        k.bar.origin = (r.x, r.y);
        k.bar.set_enabled(CROP, !k.frame.whole());
        let size = tr!("dimensions", width = f.width.to_string(), height = f.height.to_string());
        k.bar.set_text(SIZE, &size);
    }

    pub(crate) fn crop_bar_event(&mut self, ev: &Event, ctx: &Ctx) -> Reply {
        self.sync_crop_bar(ctx);
        let Some(k) = &mut self.crop else {
            return Reply::none();
        };
        match repriseapp::keys::form_input(&mut k.bar, ev, ctx) {
            Some(form::Event::Pressed(CROP)) => self.apply_crop(),
            Some(form::Event::Pressed(CANCEL)) => self.end_crop(),
            Some(form::Event::Changed(id)) => {
                if let Some((_, aspect)) = SHAPES.into_iter().find(|s| s.0 == id) {
                    k.frame.keep(aspect);
                    self.crop_shape = aspect;
                }
                Reply::redraw()
            }
            Some(form::Event::None) | None => Reply::none(),
            Some(_) => Reply::redraw(),
        }
    }

    /// `None` for a key the frame does not take.
    pub(crate) fn crop_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        self.crop.as_ref()?;
        match k.sym {
            keysym::RETURN | keysym::KP_ENTER if k.mods.alt => return None,
            keysym::RETURN | keysym::KP_ENTER => return Some(self.apply_crop()),
            keysym::ESCAPE => return Some(self.end_crop()),
            _ if k.mods.alt => {
                let bar = Event::Key(k.clone());
                return Some(self.crop_bar_event(&bar, ctx)).filter(|r| *r != Reply::none());
            }
            _ => {}
        }
        let lay = self.view_layout(ctx);
        let was = self.crop_layout(&lay)?;
        let held = (k.mods.shift, k.mods.ctrl);
        let moved = self.crop.as_mut()?.frame.key(k.sym, held, &was)?;
        if moved { self.crop_moved(&was, &lay, ctx) } else { Some(Reply::none()) }
    }

    /// Draws what the frame changed since `was`, in the same `lay`.
    fn crop_moved(&self, was: &cropframe::Layout, lay: &Layout, ctx: &Ctx) -> Option<Reply> {
        let now = self.crop_layout(lay)?;
        let mut rects = vec![self.crop_bar_rect(ctx)];
        rects.extend(cropframe::changed(was, &now).map(|r| r.logical_at(lay.d)));
        Some(Reply::changed(rects))
    }

    /// A left press while the frame is up: the bar's, the frame's or the picture's, which the
    /// scrollbars do not share.
    pub(crate) fn crop_press(&mut self, p: PointerInput, lay: &Layout, ctx: &Ctx) -> Option<Reply> {
        self.crop.as_ref()?;
        let PointerInput::Press { x, y, .. } = p else {
            return None;
        };
        if self.crop_bar_rect(ctx).contains(x, y) {
            return Some(self.crop_bar_event(&Event::Pointer(p), ctx));
        }
        if !lay.view.contains(x, y) || self.view.bar_at(lay, x, y).is_some() {
            return None;
        }
        let at = self.crop_layout(lay)?;
        let k = self.crop.as_mut()?;
        k.at = (x, y);
        k.frame.press(&at, at_device((x, y), lay));
        Some(Reply::none())
    }

    /// Scrolls the picture while the pointer is past the box; `None` without a drag.
    pub(crate) fn crop_drag(
        &mut self,
        (x, y): (i32, i32),
        lay: &Layout,
        ctx: &Ctx,
    ) -> Option<Reply> {
        let was = self.crop_layout(lay)?;
        let k = self.crop.as_mut().filter(|k| k.frame.dragging())?;
        k.at = (x, y);
        let to = at_device((x, y), lay);
        let moved = k.frame.motion(&was, to);
        let pointer = k.frame.shape(&was, to);
        let tick = !lay.view.contains(x, y) && lay.range() != (0, 0);
        let drawn = if moved { self.crop_moved(&was, lay, ctx)? } else { Reply::none() };
        Some(Reply { tick, pointer, ..drawn })
    }

    /// While a drag of the frame rests past the box the picture scrolls toward it.
    pub(crate) fn crop_tick(&mut self, ctx: &Ctx) -> Reply {
        let lay = self.view_layout(ctx);
        let Some(at) = (self.crop.as_ref()).filter(|k| k.frame.dragging()).map(|k| k.at) else {
            return Reply::none();
        };
        let past = |at: i32, lo: i32, hi: i32| (at - at.clamp(lo, hi - 1)) as f64 * lay.d;
        let step = |v: f64| (v.round() as i32).clamp(-SCROLL_STEP, SCROLL_STEP);
        let v = lay.view;
        let by = (step(past(at.0, v.x, v.right())), step(past(at.1, v.y, v.bottom())));
        if !self.view.pan(by.0, by.1, &lay) {
            return Reply::none();
        }
        let lay = self.view_layout(ctx);
        let drag = self.crop_drag(at, &lay, ctx).unwrap_or_default();
        Reply { redraw: true, ..drag }
    }

    pub(crate) fn crop_release(&mut self, p: PointerInput, ctx: &Ctx) -> Option<Reply> {
        let k = self.crop.as_mut()?;
        if k.frame.release() {
            return Some(Reply::redraw());
        }
        let lit = self.view.release();
        let bar = self.crop_bar_event(&Event::Pointer(p), ctx);
        Some(self.lit(lit, ctx).and(bar))
    }

    /// The pointer's shape, and whether the bar's buttons relit.
    pub(crate) fn crop_hover(&mut self, p: PointerInput, lay: &Layout, ctx: &Ctx) -> (Shape, bool) {
        let PointerInput::Motion { x, y } = p else {
            return Default::default();
        };
        if self.crop.is_none() || self.view.dragging() {
            return Default::default();
        }
        let bar = self.crop_bar_event(&Event::Pointer(p), ctx).redraw;
        let over = self.view.bar_at(lay, x, y).is_none();
        let shape = (self.crop_layout(lay).filter(|_| over))
            .zip(self.crop.as_ref())
            .map(|(at, k)| k.frame.shape(&at, at_device((x, y), lay)));
        (shape.unwrap_or_default(), bar)
    }

    /// The frame over the picture on `c`'s device px, whose (0, 0) is device px `origin`.
    pub(crate) fn draw_crop(&self, c: &mut Canvas, lay: &Layout, origin: (i32, i32)) {
        if let Some(at) = self.crop_layout(lay) {
            cropframe::draw(c, &at, origin);
        }
    }

    pub(crate) fn draw_crop_bar(&mut self, c: &mut Canvas, ctx: &Ctx) {
        self.sync_crop_bar(ctx);
        let r = self.crop_bar_rect(ctx);
        if let Some(k) = &self.crop {
            c.fill_rect(r, ctx.theme.colors.button_face);
            let paint = ctx.theme.paint();
            let px = ctx.theme.fonts.size_px;
            c.with_clip(r, |c| form::draw(c, &ctx.text, &paint, &k.bar, false, px));
        }
    }

    /// Returns the frame's node, which has the keyboard.
    pub(crate) fn access_crop(&self, tree: &mut Tree, lay: &Layout, ctx: &Ctx) -> Option<NodeId> {
        let k = self.crop.as_ref()?;
        k.bar.access(tree, ROOT, &ctx.text, ctx.theme.fonts.size_px);
        let f = self.crop_layout(lay)?.frame;
        let logical = |v: i32| (f64::from(v) / lay.d).round() as i32;
        let r = Rect::new(logical(f.x), logical(f.y), logical(f.width), logical(f.height));
        Some(cropframe::access(&k.frame, r.intersect(&lay.view), tree, ROOT))
    }
}
