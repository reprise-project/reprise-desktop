//! Image > Crop: a frame on the picture shown and a bar over it with Crop, Cancel and the shapes
//! the frame can keep. Crop, or Enter, opens Save As for what the frame holds, as a new file or
//! over the shown one; the frame stays until that is saved, Esc or Cancel takes it off, or another
//! picture shows.

use super::*;
use crate::save::Shown;
use repriseapp::{KeyInput, PointerInput};
use reprisekit::access::ROOT;
use reprisekit::access::accesskit::NodeId;
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::cropframe::{self, Aspect, CropFrame};
use reprisekit::controls::form::{self, Form, Item, button_need};
use reprisekit::controls::imageview::{Layout, device};
use reprisekit::keycap::shown_chord;
use reprisekit::kit_tr;
use reprisekit::pointer::Shape;
use reprisekit::textedit::keysym;

const CROP: &str = "crop";
const CANCEL: &str = "cancel";
const SIZE: &str = "size";
const SHAPE: &str = "shape";
const SHAPES: [(&str, Aspect); 4] = [
    ("free", Aspect::Free),
    ("square", Aspect::Square),
    ("3:2", Aspect::ThreeTwo),
    ("4:5", Aspect::FourFive),
];

const MARGIN: i32 = 8;
const BAR_H: i32 = BUTTON_H + 2 * MARGIN;
/// What a second row adds to the bar, in a window too narrow for the shapes beside the buttons.
const ROW_H: i32 = 24;
const LABEL_H: i32 = 13;
/// Between two shapes.
const SHAPE_GAP: i32 = 12;
/// The room the bar gives the frame's size, "99999 x 99999" with some to spare.
const SIZE_W: i32 = 160;
/// Device px a tick scrolls the picture at most while a drag rests past the box.
const SCROLL_STEP: i32 = 24;

pub(crate) struct Crop {
    pub(crate) frame: CropFrame,
    bar: Form,
    /// Where the buttons end and how far the shapes reach from their label on, 100% px.
    ends: (i32, i32),
    /// The pointer during a drag of the frame, logical px.
    at: (i32, i32),
}

/// The bar and its [`Crop::ends`], the shapes placed from 0 on.
fn bar(ctx: &Ctx) -> (Form, (i32, i32)) {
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
    items.push(Item::label(SIZE, Rect::new(0, 0, SIZE_W, LABEL_H), ""));
    let need = |label: &str| {
        let (shown, _) = reprisekit::text::split_mnemonic(label);
        u.design(ctx.text.measure(&shown, false, px))
    };
    let label = tr!("crop-shape");
    let w = need(&label);
    items.push(Item::label(SHAPE, Rect::new(0, 0, w, LABEL_H), &label));
    x = w + SHAPE_GAP;
    let labels = [
        tr!("crop-free"),
        tr!("crop-square"),
        tr!("crop-three-two"),
        tr!("crop-four-five"),
    ];
    let mark = u.design(ctx.theme.controls().radio_label);
    for ((id, aspect), label) in SHAPES.into_iter().zip(labels) {
        items.push(Item::radio(id, x, 0, &label, SHAPE).checked(aspect == Aspect::Free));
        x += mark + need(&label) + SHAPE_GAP;
    }
    (Form::new(items), (buttons, x))
}

impl Crop {
    /// Whether a bar `w` 100% px wide has the shapes in a second row.
    fn two_rows(&self, w: i32) -> bool {
        self.ends.0 + self.ends.1 > w
    }

    /// Places the shapes and the frame's size for a bar `w` 100% px wide.
    fn place(&mut self, w: i32) {
        let (buttons, shapes) = self.ends;
        let (x, y, size) = match self.two_rows(w) {
            true => (MARGIN, MARGIN + ROW_H, buttons),
            false => (buttons, MARGIN, buttons + shapes),
        };
        let from = self.bar.item(SHAPE).map_or(0, |i| i.rect.x);
        for id in SHAPES.map(|(id, _)| id).into_iter().chain([SHAPE]) {
            if let Some(it) = self.bar.item_mut(id) {
                it.rect.x += x - from;
                it.rect.y = y + (BUTTON_H - it.rect.height) / 2;
            }
        }
        if let Some(it) = self.bar.item_mut(SIZE) {
            (it.rect.x, it.rect.y) = (size, MARGIN + (BUTTON_H - LABEL_H) / 2);
        }
    }
}

/// Logical `(x, y)` in the layout's device px.
fn at_device((x, y): (i32, i32), lay: &Layout) -> (i32, i32) {
    (device(x, lay.d), device(y, lay.d))
}

impl Viewer {
    pub(crate) fn start_crop(&mut self, ctx: &Ctx) {
        if self.picture.is_none() {
            return;
        }
        self.focus_pane(strip::Pane::Picture, false, ctx);
        self.view.release();
        let (bar, ends) = bar(ctx);
        self.crop = Some(Crop {
            frame: CropFrame::new(self.view.shown_size()),
            bar,
            ends,
            at: (0, 0),
        });
        self.note = Some(tr!(
            "crop-hint",
            enter = shown_chord("Enter"),
            escape = shown_chord("Esc")
        ));
    }

    fn end_crop(&mut self) -> Reply {
        self.crop = None;
        self.note = None;
        Reply::redraw()
    }

    /// Save As for what the frame holds; the whole picture while it holds all of it.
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

    /// Crop's button or Enter; nothing while the frame holds the whole picture.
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

    /// The bar's height over the picture's box, 0 without a crop.
    pub(crate) fn crop_bar_h(&self, ctx: &Ctx) -> i32 {
        let u = ctx.theme.text;
        match &self.crop {
            Some(k) if k.two_rows(u.design(self.client(ctx).width)) => u.len(BAR_H + ROW_H),
            Some(_) => u.len(BAR_H),
            None => 0,
        }
    }

    fn crop_bar_rect(&self, ctx: &Ctx) -> Rect {
        let (r, h) = (self.box_rect(ctx), self.crop_bar_h(ctx));
        Rect::new(r.x, r.y - h, r.width, h)
    }

    /// The bar at its place in the window, saying the frame's size; Crop greys while the frame
    /// holds the whole picture.
    fn sync_crop_bar(&mut self, ctx: &Ctx) {
        let r = self.crop_bar_rect(ctx);
        let Some(k) = &mut self.crop else {
            return;
        };
        let f = k.frame.rect();
        k.place(ctx.theme.text.design(r.width));
        k.bar.origin = (r.x, r.y);
        k.bar.set_enabled(CROP, !k.frame.whole());
        let size = tr!(
            "dimensions",
            width = f.width.to_string(),
            height = f.height.to_string()
        );
        k.bar.set_text(SIZE, &size);
    }

    /// `ev` for the bar's buttons; what it asks to redraw or run.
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
                }
                Reply::redraw()
            }
            Some(form::Event::None) | None => Reply::none(),
            Some(_) => Reply::redraw(),
        }
    }

    /// Enter, Esc, the arrows and the bar's access keys while the frame is up; None for any other
    /// key.
    pub(crate) fn crop_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        self.crop.as_ref()?;
        match k.sym {
            keysym::RETURN | keysym::KP_ENTER => return Some(self.apply_crop()),
            keysym::ESCAPE => return Some(self.end_crop()),
            _ if k.mods.alt => {
                let bar = Event::Key(k.clone());
                return Some(self.crop_bar_event(&bar, ctx)).filter(|r| *r != Reply::none());
            }
            _ => {}
        }
        let lay = self.crop_layout(&self.view_layout(ctx))?;
        let held = (k.mods.shift, k.mods.ctrl);
        let moved = self.crop.as_mut()?.frame.key(k.sym, held, &lay)?;
        Some(match moved {
            true => Reply::redraw(),
            false => Reply::none(),
        })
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

    /// The pointer at `(x, y)` during a drag of the frame, which scrolls the picture while it is
    /// past the box; None without one.
    pub(crate) fn crop_drag(&mut self, (x, y): (i32, i32), lay: &Layout) -> Option<Reply> {
        let at = self.crop_layout(lay)?;
        let k = self.crop.as_mut().filter(|k| k.frame.dragging())?;
        k.at = (x, y);
        let to = at_device((x, y), lay);
        Some(Reply {
            redraw: k.frame.motion(&at, to),
            tick: !lay.view.contains(x, y) && lay.range() != (0, 0),
            pointer: k.frame.shape(&at, to),
            ..Reply::none()
        })
    }

    /// While a drag of the frame rests past the box the picture scrolls toward it.
    pub(crate) fn crop_tick(&mut self, ctx: &Ctx) -> Reply {
        let lay = self.view_layout(ctx);
        let Some(at) = (self.crop.as_ref())
            .filter(|k| k.frame.dragging())
            .map(|k| k.at)
        else {
            return Reply::none();
        };
        let past = |at: i32, lo: i32, hi: i32| (at - at.clamp(lo, hi - 1)) as f64 * lay.d;
        let step = |v: f64| (v.round() as i32).clamp(-SCROLL_STEP, SCROLL_STEP);
        let v = lay.view;
        let by = (
            step(past(at.0, v.x, v.right())),
            step(past(at.1, v.y, v.bottom())),
        );
        if !self.view.pan(by.0, by.1, &lay) {
            return Reply::none();
        }
        let lay = self.view_layout(ctx);
        let drag = self.crop_drag(at, &lay).unwrap_or_default();
        Reply {
            redraw: true,
            ..drag
        }
    }

    /// The left button's release while the frame is up.
    pub(crate) fn crop_release(&mut self, p: PointerInput, ctx: &Ctx) -> Option<Reply> {
        let k = self.crop.as_mut()?;
        if k.frame.release() {
            return Some(Reply::redraw());
        }
        let lit = self.view.release();
        let bar = self.crop_bar_event(&Event::Pointer(p), ctx);
        Some(self.lit(lit, ctx).and(bar))
    }

    /// The pointer's shape over the frame, and whether the bar's buttons light or put out.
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
            let paint = Paint {
                s: 1,
                ..ctx.theme.paint()
            };
            let px = ctx.theme.fonts.size_px;
            c.with_clip(r, |c| form::draw(c, &ctx.text, &paint, &k.bar, false, px));
        }
    }

    /// The bar's buttons and the frame, which has the keyboard.
    pub(crate) fn access_crop(&self, tree: &mut Tree, lay: &Layout, ctx: &Ctx) -> Option<NodeId> {
        let k = self.crop.as_ref()?;
        k.bar.access(tree, ROOT, &ctx.text, ctx.theme.fonts.size_px);
        let f = self.crop_layout(lay)?.frame;
        let logical = |v: i32| (f64::from(v) / lay.d).round() as i32;
        let r = Rect::new(
            logical(f.x),
            logical(f.y),
            logical(f.width),
            logical(f.height),
        );
        Some(cropframe::access(
            &k.frame,
            r.intersect(&lay.view),
            tree,
            ROOT,
        ))
    }
}
