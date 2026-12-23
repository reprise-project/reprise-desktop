//! ARGB8888 CPU canvas and its fill, bevel and blit primitives.

use std::time::Duration;

use crate::textedit::{Preedit, TextSpot};
use crate::theme::Color;

mod blit;
mod encode;
mod geometry;
mod paint;
mod target;
#[cfg(test)]
mod tests;

pub use encode::{is_opaque, opaque_rgb, straight_rgba, to_png, to_png_with_alpha, write_preview};
pub use geometry::{Fill, Insets, Rect, RectF, fit_size, nine_source};
pub use paint::{EdgeStyle, rounded_border, rounded_fill};
pub use target::{Lcd, Order, Subpixel, Target, Turn, draw_scale, published};

/// A label tip a form drew no pixels for yet: its whole text and the pointer, in device px.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportedTip {
    pub text: String,
    pub at: (i32, i32),
}

/// A tip for the host to show now, or once the pointer has rested on what offered it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pending {
    Reported(ReportedTip),
    Offered(ReportedTip),
}

/// What a frame tells its host of itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Told {
    /// What the frame changed ([`Canvas::report_damage`]); `None` is the whole canvas.
    damage: Option<Vec<Rect>>,
    /// Where the focused edit's caret blinks ([`Canvas::report_caret`]).
    caret: Option<Rect>,
}

/// A canvas has a logical size, which drawing calls measure in, and a
/// scale: each logical pixel is `scale` x `scale` device pixels of
/// `pixels`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    /// Row-major premultiplied ARGB, `width * scale` by `height * scale`.
    pub pixels: Vec<u32>,
    /// What drawing may touch, inside the bounds; `None` is the whole canvas.
    /// Set by [`Canvas::with_clip`] and [`Canvas::clip_as_part`].
    clip: Option<Rect>,
    scale: i32,
    /// The input method's preedit, for the focused edit to show at its caret.
    /// Boxed like `spot`: canvases are held by value and rarely carry either.
    preedit: Option<Box<Preedit>>,
    spot: Option<Box<TextSpot>>,
    /// A tip waiting for the host to draw it over everything ([`Canvas::report_tip`],
    /// [`Canvas::offer_tip`]).
    tip: Option<Box<Pending>>,
    /// Rows at the top drawn clear for the frame's glass ([`Canvas::report_glass_top`]).
    glass_top: i32,
    /// Boxed like `spot`; `None` when it would hold nothing.
    told: Option<Box<Told>>,
    /// The frame changed what the window's reader tree reads ([`Canvas::report_reread`]).
    reread: bool,
    /// The host's clock and what moving parts asked of it ([`Canvas::set_clock`]); boxed, as
    /// only an active window's canvas carries it.
    motion: Option<Box<Motion>>,
    /// Parts that move only for show keep still ([`Canvas::set_reduce_motion`]).
    reduce_motion: bool,
    /// A blinking caret is in its hidden half ([`Canvas::set_caret_on`]).
    caret_off: bool,
    /// The subpixel order smoothed text on an opaque ground draws in ([`Canvas::text_lcd`]).
    text_lcd: TextLcd,
}

/// Whose subpixel order a canvas's smoothed text takes. One byte: a canvas is held by value in
/// many places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextLcd {
    /// The renderer's, on a scale-1 canvas.
    Renderer,
    /// The canvas's own ([`Canvas::with_target`]).
    Own(Lcd),
    /// None: greys, inside [`Canvas::without_lcd`].
    Grey,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Motion {
    clock: Duration,
    /// The window's default-button pulse ([`Canvas::set_pulse`]).
    pulse: crate::anim::Pulse,
    asked: Option<FrameAsk>,
    /// Where pulses rest until the host stirs them ([`Canvas::report_rest`]).
    rests: Vec<Rect>,
    /// The frame answers the parts' asks alone on a kept canvas ([`Canvas::motion_only`]).
    only: bool,
}

/// A moving part's ask: the host draws the window again `after` from this frame, and while
/// nothing else changed only `rects` (in the canvas's coordinates) need showing anew.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameAsk {
    pub after: Duration,
    pub rects: Vec<Rect>,
}

/// One premultiplied pixel with all four channels scaled by `num / den`.
fn fade_px(p: u32, num: u32, den: u32) -> u32 {
    let ch = |shift: u32| ((p >> shift) & 0xFF) * num / den.max(1);
    (ch(24) << 24) | (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// One premultiplied pixel with its colour channels set to their luminance (BT.601 weights).
fn grey_px(p: u32) -> u32 {
    let ch = |shift: u32| (p >> shift) & 0xFF;
    let y = (ch(16) * 77 + ch(8) * 150 + ch(0) * 29) >> 8;
    (p & 0xFF00_0000) | (y << 16) | (y << 8) | y
}

/// Premultiplied `s` over `d`, alpha included: `s + d * (255 - sa) / 255`
/// per channel.
fn over_px(s: u32, d: u32) -> u32 {
    let sa = (s >> 24) & 0xFF;
    // The blend's own result in these cases, without the four divisions.
    if sa == 0xFF || d == 0 {
        return s;
    }
    if s == 0 {
        return d;
    }
    let blend = |sc: u32, dc: u32| -> u32 { sc + dc * (255 - sa) / 255 };
    let a = blend(sa, (d >> 24) & 0xFF);
    let r = blend((s >> 16) & 0xFF, (d >> 16) & 0xFF);
    let g = blend((s >> 8) & 0xFF, (d >> 8) & 0xFF);
    let b = blend(s & 0xFF, d & 0xFF);
    a << 24 | r << 16 | g << 8 | b
}

/// [`over_px`] rounded to the nearest per channel, for pixels a part composes itself.
pub(crate) fn over_round(s: u32, d: u32) -> u32 {
    let k = 255 - (s >> 24);
    let ch = |sh: u32| {
        let (sc, dc) = ((s >> sh) & 0xFF, (d >> sh) & 0xFF);
        (sc + (dc * k + 127) / 255).min(255) << sh
    };
    ch(24) | ch(16) | ch(8) | ch(0)
}

/// Premultiplied `s` screened onto `d`, per channel `s + d - s * d / 255`
/// rounded: a valid premultiplied pixel never darker than `d`.
fn screen_px(s: u32, d: u32) -> u32 {
    let ch = |k: u32| {
        let (sc, dc) = ((s >> k) & 0xFF, (d >> k) & 0xFF);
        sc + dc - (sc * dc + 127) / 255
    };
    let a = ch(24);
    a << 24 | ch(16).min(a) << 16 | ch(8).min(a) << 8 | ch(0).min(a)
}

/// `a` moved toward each `(b, l)` by `l / 255`, the moves added up per
/// premultiplied channel, rounded and cut to 0..=255, and alpha raised to
/// the largest colour channel so the pixel stays premultiplied. One move
/// is `a` and `b` blended by `l`.
fn mix_px(a: u32, moves: impl Iterator<Item = (u32, u32)> + Clone) -> u32 {
    let ch = |shift: u32| {
        let x = ((a >> shift) & 0xFF) as i32;
        let moved: i32 = moves
            .clone()
            .map(|(b, l)| l as i32 * (((b >> shift) & 0xFF) as i32 - x))
            .sum();
        (255 * x + moved + 127).div_euclid(255).clamp(0, 255) as u32
    };
    let (r, g, b) = (ch(16), ch(8), ch(0));
    (ch(24).max(r).max(g).max(b) << 24) | (r << 16) | (g << 8) | b
}

/// [`mix_px`] of one or two moves (a level of 0 adds none) written out, for the crossfades each
/// frame of a transition runs.
#[inline]
fn mix2_px(a: u32, (b, lb): (u32, u32), (c, lc): (u32, u32)) -> u32 {
    let (lb, lc) = (lb as i32, lc as i32);
    let ch = |shift: u32| {
        let x = ((a >> shift) & 0xFF) as i32;
        let moved =
            lb * (((b >> shift) & 0xFF) as i32 - x) + lc * (((c >> shift) & 0xFF) as i32 - x);
        (255 * x + moved + 127).div_euclid(255).clamp(0, 255) as u32
    };
    let (r, g, b) = (ch(16), ch(8), ch(0));
    (ch(24).max(r).max(g).max(b) << 24) | (r << 16) | (g << 8) | b
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Canvas::with_scale(width, height, 1)
    }

    /// New fully transparent canvas `width` x `height` logical pixels at
    /// `scale` device pixels each (`scale <= 0` counts as 1).
    pub fn with_scale(width: u32, height: u32, scale: i32) -> Self {
        let scale = scale.max(1);
        let (dw, dh) = (width * scale as u32, height * scale as u32);
        Canvas {
            width,
            height,
            // Widened first: a u32 product wraps past 65k a side, and a
            // wrapped length is a canvas whose pixels are not there.
            pixels: vec![0; dw as usize * dh as usize],
            clip: None,
            scale,
            preedit: None,
            spot: None,
            tip: None,
            glass_top: 0,
            told: None,
            reread: false,
            motion: None,
            reduce_motion: false,
            caret_off: false,
            text_lcd: TextLcd::Renderer,
        }
    }

    /// A clear canvas drawn for `target`: at its scale, its text in its subpixel order.
    pub fn with_target(width: u32, height: u32, target: Target) -> Self {
        let mut c = Canvas::with_scale(width, height, target.scale());
        c.text_lcd = target.lcd().map_or(TextLcd::Renderer, TextLcd::Own);
        c
    }

    /// A canvas over `pixels`, row-major premultiplied ARGB, which must
    /// hold `width * height` of them.
    pub fn from_pixels(width: u32, height: u32, pixels: Vec<u32>) -> Self {
        debug_assert_eq!(pixels.len(), width as usize * height as usize);
        Canvas {
            width,
            height,
            pixels,
            clip: None,
            scale: 1,
            preedit: None,
            spot: None,
            tip: None,
            glass_top: 0,
            told: None,
            reread: false,
            motion: None,
            reduce_motion: false,
            caret_off: false,
            text_lcd: TextLcd::Renderer,
        }
    }

    /// `frames`, all one size, stacked top to bottom: a vertical part atlas.
    pub fn stacked(frames: &[Canvas]) -> Canvas {
        let (w, h) = (frames[0].width, frames[0].height);
        debug_assert!(
            frames
                .iter()
                .all(|f| (f.width, f.height, f.scale) == (w, h, 1))
        );
        let pixels = frames
            .iter()
            .flat_map(|f| f.pixels.iter().copied())
            .collect();
        Canvas::from_pixels(w, h * frames.len() as u32, pixels)
    }

    /// A transparent canvas for part of this one, drawn and then blitted
    /// back onto it: the same scale, and the preedit, so an edit drawn
    /// there shows it.
    pub fn scratch(&self, width: u32, height: u32) -> Canvas {
        let mut c = Canvas::with_scale(width, height, self.scale);
        c.preedit = self.preedit.clone();
        c.set_clock(self.clock());
        if let Some(m) = &self.motion {
            c.set_pulse(m.pulse);
        }
        c.reduce_motion = self.reduce_motion;
        c.caret_off = self.caret_off;
        c.text_lcd = self.text_lcd;
        c
    }

    /// Limits drawing on this canvas to what shows of it once it is blitted over `at` on `onto`, so
    /// a frame clipped to one rect leaves the rest of a scratch canvas alone too.
    pub(crate) fn clip_as_part(&mut self, onto: &Canvas, at: Rect) {
        if let Some(clip) = onto.clip {
            let seen = clip.intersect(&at);
            let seen = Rect::new(seen.x - at.x, seen.y - at.y, seen.width, seen.height);
            self.clip = Some(self.area().intersect(&seen));
        }
    }

    /// The coverage of what `draw` inks into this clear canvas in the colour it is handed, one
    /// byte per device pixel: drawn white, read back from the red channel.
    pub fn ink_coverage(mut self, draw: impl FnOnce(&mut Canvas, Color)) -> Vec<u8> {
        self.text_lcd = TextLcd::Grey;
        draw(&mut self, Color::rgb(0xFF, 0xFF, 0xFF));
        self.pixels.iter().map(|&p| (p >> 16) as u8).collect()
    }

    pub fn set_preedit(&mut self, preedit: Option<Preedit>) {
        self.preedit = preedit.map(Box::new);
    }

    pub fn preedit(&self) -> Option<&Preedit> {
        self.preedit.as_deref()
    }

    /// The focused edit says where it is; one frame has one focused edit,
    /// so a later report replaces an earlier one.
    pub fn report_spot(&mut self, spot: TextSpot) {
        self.spot = Some(Box::new(spot));
    }

    pub fn take_spot(&mut self) -> Option<TextSpot> {
        self.spot.take().map(|s| *s)
    }

    /// A form reports the tip of the ellipsized label the pointer rests on; the host draws it
    /// last, over the form's popups ([`crate::controls::form::draw_tip`]).
    pub fn report_tip(&mut self, tip: ReportedTip) {
        self.tip = Some(Box::new(Pending::Reported(tip)));
    }

    pub fn take_tip(&mut self) -> Option<ReportedTip> {
        match self.tip.take().map(|t| *t) {
            Some(Pending::Reported(tip)) => Some(tip),
            offer => {
                self.tip = offer.map(Box::new);
                None
            }
        }
    }

    /// A list view offers the whole text of the cut cell the pointer is on; the host shows it as
    /// a reported tip once the pointer has rested there. A reported tip wins over it.
    pub fn offer_tip(&mut self, tip: ReportedTip) {
        if self.tip.is_none() {
            self.tip = Some(Box::new(Pending::Offered(tip)));
        }
    }

    pub fn take_offer(&mut self) -> Option<ReportedTip> {
        match self.tip.take().map(|t| *t) {
            Some(Pending::Offered(tip)) => Some(tip),
            report => {
                self.tip = report.map(Box::new);
                None
            }
        }
    }

    /// The top `rows` of a window's canvas are drawn clear for the frame's glass to show
    /// through ([`crate::look::client_glass`]); the host reads the deepest report of a frame.
    pub fn report_glass_top(&mut self, rows: i32) {
        self.glass_top = self.glass_top.max(rows);
    }

    pub fn take_glass_top(&mut self) -> i32 {
        std::mem::take(&mut self.glass_top)
    }

    /// An app that keeps its canvas between frames reports each logical-px rect it redrew; a
    /// frame with no report changed the whole canvas.
    pub fn report_damage(&mut self, r: Rect) {
        let told = self.told.get_or_insert_default();
        told.damage.get_or_insert_default().push(r);
    }

    /// `r` changed too: added to a partial damage report, while a whole-canvas one stays whole.
    pub fn widen_damage(&mut self, r: Rect) {
        if let Some(d) = self.told.as_mut().and_then(|t| t.damage.as_mut()) {
            d.push(r);
        }
    }

    /// The focused edit's caret blinks inside `r` (logical px), shown or hidden: the host answers
    /// a blink by drawing `r` alone again. A caret nobody reports has the whole window drawn.
    pub fn report_caret(&mut self, r: Rect) {
        self.told.get_or_insert_default().caret = Some(r);
    }

    /// The half of the blink the host draws this frame in, for an edit whose caret nobody else
    /// times. A canvas nobody tells shows the caret.
    pub fn set_caret_on(&mut self, on: bool) {
        self.caret_off = !on;
    }

    pub fn caret_on(&self) -> bool {
        !self.caret_off
    }

    /// The rect reported last, cut to the canvas.
    pub fn take_caret(&mut self) -> Option<Rect> {
        let r = self.take_told(|t| t.caret.take())?;
        Some(r.intersect(&self.bounds()))
    }

    /// The host's animation clock: set only while the window has the keyboard and the host
    /// draws it again when a part asks ([`Canvas::ask_frame`]). A part that moves draws its
    /// phase at this time, and its resting look without one.
    pub fn set_clock(&mut self, at: Option<Duration>) {
        self.motion = at.map(|clock| {
            Box::new(Motion {
                clock,
                pulse: crate::anim::Pulse::new(Duration::ZERO),
                asked: None,
                rests: Vec::new(),
                only: false,
            })
        });
    }

    pub fn clock(&self) -> Option<Duration> {
        self.motion.as_ref().map(|m| m.clock)
    }

    /// The window's default-button pulse, kept by the host from frame to frame; without one a
    /// canvas's pulse starts at host clock zero. Nothing on a canvas without a clock.
    pub fn set_pulse(&mut self, pulse: crate::anim::Pulse) {
        if let Some(m) = self.motion.as_deref_mut() {
            m.pulse = pulse;
        }
    }

    /// How lit a default button is and when it next wants a frame ([`crate::anim::Pulse::light`]);
    /// none under reduce motion or without a clock.
    pub fn pulse_light(&self) -> Option<(f64, Option<Duration>)> {
        let m = self.motion.as_deref().filter(|_| !self.reduce_motion)?;
        Some(m.pulse.light(m.clock))
    }

    /// A pulse in `r` (logical px) rests and asks no frames: the host draws the window again
    /// when input stirs it ([`crate::anim::Pulse::stir`]).
    pub fn report_rest(&mut self, r: Rect) {
        if let Some(m) = self.motion.as_deref_mut() {
            m.rests.push(r);
        }
    }

    pub fn take_rests(&mut self) -> Vec<Rect> {
        (self.motion.as_mut()).map_or_else(Vec::new, |m| std::mem::take(&mut m.rests))
    }

    /// `[effects] reduce_motion`: a part that moves only for show (a default button's pulse)
    /// draws its resting look and asks for no frames. A running bar's glint and a level meter
    /// still read [`Canvas::clock`], as docs/configuration.md keeps progress moving.
    pub fn set_reduce_motion(&mut self, on: bool) {
        self.reduce_motion = on;
    }

    /// A frame the host draws without an event (a moving part's) changed what a screen reader
    /// reads: the host rebuilds the window's reader tree after it.
    pub fn report_reread(&mut self) {
        self.reread = true;
    }

    pub fn take_reread(&mut self) -> bool {
        std::mem::take(&mut self.reread)
    }

    /// Whether the host draws this frame only because a part asked for it, on the canvas the
    /// app kept from its last frame: an app may redraw just its moving parts and report them as
    /// the frame's damage.
    pub fn motion_only(&self) -> bool {
        self.motion.as_ref().is_some_and(|m| m.only)
    }

    /// Marks the frame as [`Canvas::motion_only`]; nothing on a canvas without a clock.
    pub fn set_motion_only(&mut self, on: bool) {
        if let Some(m) = self.motion.as_deref_mut() {
            m.only = on;
        }
    }

    /// A part moving in `r` (logical px) wants the window drawn again `after` from now; a
    /// canvas without a clock asks nothing. The frame's asks merge: the soonest wait, every rect.
    pub fn ask_frame(&mut self, after: Duration, r: Rect) {
        let Some(m) = self.motion.as_deref_mut() else {
            return;
        };
        match m.asked.as_mut() {
            Some(a) => {
                a.after = a.after.min(after);
                a.rects.push(r);
            }
            None => {
                m.asked = Some(FrameAsk {
                    after,
                    rects: vec![r],
                })
            }
        }
    }

    pub fn take_frame_ask(&mut self) -> Option<FrameAsk> {
        self.motion.as_mut().and_then(|m| m.asked.take())
    }

    pub fn take_damage(&mut self) -> Option<Vec<Rect>> {
        self.take_told(|t| t.damage.take())
    }

    fn take_told<T>(&mut self, take: impl FnOnce(&mut Told) -> Option<T>) -> Option<T> {
        let told = self.told.as_deref_mut()?;
        let out = take(told);
        if *told == Told::default() {
            self.told = None;
        }
        out
    }

    pub fn scale(&self) -> i32 {
        self.scale
    }

    pub fn target(&self) -> Target {
        let lcd = match self.text_lcd {
            TextLcd::Own(lcd) => Some(lcd),
            TextLcd::Renderer | TextLcd::Grey => None,
        };
        Target::plain(self.scale).with_lcd(lcd)
    }

    /// Run `f` with text drawn in greys: ink that must not fringe, as a hard shadow under text.
    pub fn without_lcd<T>(&mut self, f: impl FnOnce(&mut Canvas) -> T) -> T {
        let was = std::mem::replace(&mut self.text_lcd, TextLcd::Grey);
        let out = f(self);
        self.text_lcd = was;
        out
    }

    /// The subpixel order text drawn here takes: the canvas's own, else on a scale-1 canvas the
    /// renderer's `drawn` ([`crate::text::TextRenderer::for_target`]); none inside
    /// [`Canvas::without_lcd`].
    pub(crate) fn text_lcd(&self, drawn: Option<Lcd>) -> Option<Lcd> {
        match self.text_lcd {
            TextLcd::Own(lcd) => Some(lcd),
            TextLcd::Renderer => drawn.filter(|_| self.scale == 1),
            TextLcd::Grey => None,
        }
    }

    /// Whether every device pixel of `r` that drawing can reach is opaque.
    pub fn opaque_under(&self, r: Rect) -> bool {
        let r = r.intersect(&self.area().scaled(self.scale));
        if r.is_empty() {
            return true;
        }
        let dw = self.device_size().0 as usize;
        (r.y..r.bottom()).all(|y| {
            let row = &self.pixels[y as usize * dw..][r.x as usize..r.right() as usize];
            row.iter().all(|&p| p >> 24 == 0xFF)
        })
    }

    /// The size of `pixels`: the logical size times the scale.
    pub fn device_size(&self) -> (u32, u32) {
        let s = self.scale as u32;
        (self.width * s, self.height * s)
    }

    /// This canvas flipped left to right.
    pub fn mirrored(&self) -> Canvas {
        let mut out = self.clone();
        let w = self.device_size().0 as usize;
        if w > 0 {
            for row in out.pixels.chunks_mut(w) {
                row.reverse();
            }
        }
        out
    }

    /// These same device pixels read at `scale` (a `px * scale` icon read
    /// back as `px`): the logical size is the device size divided by it,
    /// and a side that does not divide evenly is resampled down to one
    /// that does.
    pub fn at_scale(self, scale: i32) -> Canvas {
        let s = scale.max(1) as u32;
        let (dw, dh) = self.device_size();
        let (w, h) = (dw / s, dh / s);
        let mut out = if (w * s, h * s) == (dw, dh) {
            self
        } else {
            let sw = dw as usize;
            Canvas::resample_box_from(dw, dh, w * s, h * s, |x, y| {
                self.pixels[y as usize * sw + x as usize]
            })
        };
        (out.width, out.height, out.scale, out.clip) = (w, h, s as i32, None);
        out
    }

    fn device_area(&self, r: Rect) -> Rect {
        r.intersect(&self.area()).scaled(self.scale)
    }

    /// Run `f` on this canvas's device pixels read as a scale-1 canvas, so
    /// art painted at the canvas's scale goes on pixel for pixel.
    pub fn in_device_px<T>(&mut self, f: impl FnOnce(&mut Canvas) -> T) -> T {
        let s = self.scale;
        if s == 1 {
            return f(self);
        }
        let (w, h, clip) = (self.width, self.height, self.clip);
        (self.width, self.height) = self.device_size();
        self.scale = 1;
        self.clip = clip.map(|r| r.scaled(s));
        let out = f(self);
        (self.width, self.height, self.scale, self.clip) = (w, h, s, clip);
        out
    }

    /// Run `f` with drawing limited to `r` (and any clip already set). The
    /// drawing methods honour it; code writing `pixels` directly does not.
    pub fn with_clip<T>(&mut self, r: Rect, f: impl FnOnce(&mut Canvas) -> T) -> T {
        let outer = self.clip;
        self.clip = Some(self.area().intersect(&r));
        let out = f(self);
        self.clip = outer;
        out
    }

    /// Run `f`, which draws in `r`, with `r`'s device rows upside down. A Top
    /// taskbar draws through it. `r` is cut to the bounds.
    pub fn with_rows_flipped<T>(&mut self, r: Rect, f: impl FnOnce(&mut Canvas) -> T) -> T {
        self.flip_rows(r);
        let out = f(self);
        self.flip_rows(r);
        out
    }

    /// Run `f` on a clear canvas of its own (this one's scale), `r.height`
    /// wide and `r.width` tall, and lay that picture over `r` on its side:
    /// row `k` goes down `r`'s column `k` (column `r.width - 1 - k` with
    /// `mirror`), column `j` along `r`'s row `j`. A side taskbar draws
    /// through it. The picture is cut to the bounds and clip; the clip is
    /// not turned and `f` draws with no clip.
    pub fn with_transposed<T>(
        &mut self,
        r: Rect,
        mirror: bool,
        f: impl FnOnce(&mut Canvas) -> T,
    ) -> T {
        let s = self.scale;
        let mut pic = Canvas::with_scale(r.height.max(0) as u32, r.width.max(0) as u32, s);
        let out = f(&mut pic);
        let (pw, ph) = pic.device_size();
        let (pw, ph) = (pw as i32, ph as i32);
        let area = self.area().scaled(s);
        let dw = self.device_size().0 as usize;
        for py in 0..ph {
            let dx = r.x * s + if mirror { ph - 1 - py } else { py };
            for px in 0..pw {
                let dy = r.y * s + px;
                if !area.contains(dx, dy) {
                    continue;
                }
                let v = pic.pixels[(py * pw + px) as usize];
                let i = dy as usize * dw + dx as usize;
                self.pixels[i] = over_px(v, self.pixels[i]);
            }
        }
        out
    }

    fn flip_rows(&mut self, r: Rect) {
        let d = r.intersect(&self.bounds()).scaled(self.scale);
        if d.is_empty() {
            return;
        }
        let dw = self.device_size().0 as usize;
        let (x0, x1) = (d.x as usize, d.right() as usize);
        let (mut a, mut b) = (d.y as usize, d.bottom() as usize - 1);
        while a < b {
            let (head, tail) = self.pixels.split_at_mut(b * dw);
            head[a * dw + x0..a * dw + x1].swap_with_slice(&mut tail[x0..x1]);
            a += 1;
            b -= 1;
        }
    }

    /// Whether drawing in logical `r` can change a pixel: `r` meets the bounds and the clip. A
    /// painter that works out its pixels before laying them asks first.
    pub fn reaches(&self, r: Rect) -> bool {
        !r.intersect(&self.area()).is_empty()
    }

    /// [`Canvas::reaches`] for a part that stays within `slack` px above and below `r` and may run
    /// on past its sides, as a label does.
    pub fn reaches_rows(&self, r: Rect, slack: i32) -> bool {
        let b = self.bounds();
        self.reaches(Rect::new(b.x, r.y - slack, b.width, r.height + 2 * slack))
    }

    /// Whether drawing is limited to a part of the canvas, as in a frame that draws only its moving
    /// parts again.
    pub fn clipped(&self) -> bool {
        self.clip.is_some()
    }

    /// What drawing may touch: the clip, or the whole canvas without one.
    pub fn area(&self) -> Rect {
        let b = self.bounds();
        self.clip.map_or(b, |c| c.intersect(&b))
    }

    /// Multiply every pixel (premultiplied, so all four channels) by
    /// `num / den`: the see-through drag image.
    pub fn fade(&mut self, num: u32, den: u32) {
        for p in &mut self.pixels {
            *p = fade_px(*p, num, den);
        }
    }

    /// Multiply each pixel by `strength(x, y) / 256`, `x` and `y` in
    /// device px: a fade that varies across the canvas.
    pub fn fade_by(&mut self, strength: impl Fn(i32, i32) -> u32) {
        let w = self.device_size().0.max(1) as usize;
        for (i, p) in self.pixels.iter_mut().enumerate() {
            let s = strength((i % w) as i32, (i / w) as i32).min(256);
            *p = fade_px(*p, s, 256);
        }
    }

    /// Move the pixels of `r` (logical, cut to the bounds) toward `other`'s
    /// by `level` (0.0 keeps these, 1.0 takes `other`'s exactly). Both
    /// canvases have the same size and scale.
    pub fn mix(&mut self, other: &Canvas, r: Rect, level: f32) {
        self.mix_all(&[(other, level)], r);
    }

    /// [`Canvas::mix`] toward several canvases at once. The moves add up, so
    /// each canvas shows its own level whatever the order, cut to what a
    /// premultiplied pixel holds.
    pub fn mix_all(&mut self, others: &[(&Canvas, f32)], r: Rect) {
        for (c, _) in others {
            debug_assert_eq!(
                (self.width, self.height, self.scale),
                (c.width, c.height, c.scale)
            );
        }
        self.mix_all_at(others, r, (0, 0));
    }

    /// [`Canvas::mix_all`] toward canvases holding part of this one: their top-left device pixel
    /// lies at device `(ax, ay)` here, and they cover `r`. All have the same scale.
    pub fn mix_all_at(&mut self, others: &[(&Canvas, f32)], r: Rect, (ax, ay): (i32, i32)) {
        let levels: Vec<(&Canvas, u32)> = others
            .iter()
            .map(|&(c, level)| (c, (level.clamp(0.0, 1.0) * 255.0).round() as u32))
            .filter(|&(_, l)| l > 0)
            .collect();
        if levels.is_empty() {
            return;
        }
        let r = r.intersect(&self.bounds());
        let s = self.scale;
        let dw = (self.width as i32 * s) as usize;
        let (x0, x1) = (r.x * s, (r.x + r.width) * s);
        let n = (x1 - x0).max(0) as usize;
        // Where `c`'s pixels for device row `y`, columns x0..x1, start.
        let at = |c: &Canvas, y: i32| {
            (y - ay) as usize * c.device_size().0 as usize + (x0 - ax) as usize
        };
        // A pixel all of them share stays as it is; one or two canvases (a crossfade) go row by row.
        for y in r.y * s..(r.y + r.height) * s {
            let row = y as usize * dw + x0 as usize..y as usize * dw + x1 as usize;
            if let [(b, lb)] = levels.as_slice() {
                let i = at(b, y);
                let ours = self.pixels[row].iter_mut();
                for (a, &pb) in ours.zip(&b.pixels[i..i + n]) {
                    if pb != *a {
                        *a = mix2_px(*a, (pb, *lb), (0, 0));
                    }
                }
                continue;
            }
            if let &[(b, lb), (c, lc)] = levels.as_slice() {
                let (i, j) = (at(b, y), at(c, y));
                let ours = self.pixels[row].iter_mut();
                let theirs = b.pixels[i..i + n].iter().zip(&c.pixels[j..j + n]);
                for (a, (&pb, &pc)) in ours.zip(theirs) {
                    if pb != *a || pc != *a {
                        *a = mix2_px(*a, (pb, lb), (pc, lc));
                    }
                }
                continue;
            }
            let starts: Vec<usize> = levels.iter().map(|(c, _)| at(c, y)).collect();
            for (k, i) in row.enumerate() {
                let a = self.pixels[i];
                let px = |(c, l): (&(&Canvas, u32), &usize)| (c.0.pixels[l + k], c.1);
                if levels.iter().zip(&starts).any(|o| px(o).0 != a) {
                    self.pixels[i] = mix_px(a, levels.iter().zip(&starts).map(px));
                }
            }
        }
    }

    /// [`Canvas::mix`] toward `other`'s pixels of `r` moved by `(dx, dy)` (logical), cut to the
    /// bounds; pixels the moved slice doesn't reach stay. Both have the same size and scale.
    pub fn mix_shifted(&mut self, other: &Canvas, r: Rect, by: (i32, i32), level: f32) {
        debug_assert_eq!(
            (self.width, self.height, self.scale),
            (other.width, other.height, other.scale)
        );
        self.mix_shifted_at(other, r, by, level, (0, 0));
    }

    /// [`Canvas::mix_shifted`] toward a canvas holding part of this one, its top-left device pixel
    /// at device `(ax, ay)` here; it covers `r`. Both have the same scale.
    pub fn mix_shifted_at(
        &mut self,
        other: &Canvas,
        r: Rect,
        (dx, dy): (i32, i32),
        level: f32,
        (ax, ay): (i32, i32),
    ) {
        let l = (level.clamp(0.0, 1.0) * 255.0).round() as u32;
        let src = r.intersect(&self.bounds());
        let dst =
            Rect::new(src.x + dx, src.y + dy, src.width, src.height).intersect(&self.bounds());
        if l == 0 || dst.width <= 0 || dst.height <= 0 {
            return;
        }
        let s = self.scale;
        let dw = (self.width as i32 * s) as usize;
        let ow = other.device_size().0 as usize;
        for y in dst.y * s..(dst.y + dst.height) * s {
            for x in dst.x * s..(dst.x + dst.width) * s {
                let i = y as usize * dw + x as usize;
                let j = (y - dy * s - ay) as usize * ow + (x - dx * s - ax) as usize;
                if other.pixels[j] != self.pixels[i] {
                    self.pixels[i] = mix2_px(self.pixels[i], (other.pixels[j], l), (0, 0));
                }
            }
        }
    }

    /// The smallest logical rect holding every pixel where this canvas
    /// and `other` differ, empty when none does: all a [`Canvas::mix`]
    /// between them changes. Both have the same size and scale.
    pub fn differing_rect(&self, other: &Canvas) -> Rect {
        debug_assert_eq!(
            (self.width, self.height, self.scale),
            (other.width, other.height, other.scale)
        );
        let s = self.scale;
        let dw = (self.width as i32 * s).max(1) as usize;
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, -1, -1);
        for (y, (a, b)) in self
            .pixels
            .chunks(dw)
            .zip(other.pixels.chunks(dw))
            .enumerate()
        {
            let Some(first) = a.iter().zip(b).position(|(p, q)| p != q) else {
                continue;
            };
            let last = a.iter().zip(b).rposition(|(p, q)| p != q).unwrap_or(first);
            (x0, x1) = (x0.min(first as i32), x1.max(last as i32));
            (y0, y1) = (y0.min(y as i32), y as i32);
        }
        if x1 < 0 {
            return Rect::default();
        }
        Rect::new(x0 / s, y0 / s, x1 / s - x0 / s + 1, y1 / s - y0 / s + 1)
    }

    /// The pixels under `r` as a canvas of `r`'s size at this scale, the
    /// rest of it transparent where `r` runs past the bounds.
    pub fn copy_rect(&self, r: Rect) -> Canvas {
        let mut c = self.scratch(r.width.max(0) as u32, r.height.max(0) as u32);
        let s = self.scale;
        let inside = r.intersect(&self.bounds()).scaled(s);
        if inside.is_empty() {
            return c;
        }
        let (sw, cw) = (
            (self.width as i32 * s) as usize,
            (c.width as i32 * s) as usize,
        );
        let n = inside.width as usize;
        for y in inside.y..inside.bottom() {
            let from = y as usize * sw + inside.x as usize;
            let to = (y - r.y * s) as usize * cw + (inside.x - r.x * s) as usize;
            c.pixels[to..to + n].copy_from_slice(&self.pixels[from..from + n]);
        }
        c
    }

    /// Replace this canvas's pixels inside the clip with `src`'s, a canvas of the same size and
    /// scale.
    pub fn copy_from(&mut self, src: &Canvas) {
        assert_eq!(
            (src.width, src.height, src.scale),
            (self.width, self.height, self.scale),
            "copy_from: another size"
        );
        let r = self.area().scaled(self.scale);
        let (w, n) = (self.device_size().0 as usize, r.width.max(0) as usize);
        for y in r.y..r.bottom() {
            let at = y as usize * w + r.x as usize;
            self.pixels[at..at + n].copy_from_slice(&src.pixels[at..at + n]);
        }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width as i32, self.height as i32)
    }

    /// The canvas as a StatusNotifierItem `IconPixmap` buffer: ARGB32,
    /// big-endian per pixel, straight alpha, at its device size.
    pub fn to_argb_be(&self) -> Vec<u8> {
        self.pixels
            .iter()
            .flat_map(|&p| {
                let a = p >> 24;
                let straight = |shift: u32| match a {
                    0 => 0,
                    _ => (((p >> shift) & 0xFF) * 255 + a / 2) / a,
                };
                (a << 24 | straight(16) << 16 | straight(8) << 8 | straight(0)).to_be_bytes()
            })
            .collect()
    }

    /// The top-left device pixel of logical (x, y); 0 for out-of-bounds
    /// coordinates.
    pub fn get(&self, x: i32, y: i32) -> u32 {
        if !self.bounds().contains(x, y) {
            return 0;
        }
        let (s, dw) = (self.scale as usize, self.device_size().0 as usize);
        self.pixels[y as usize * s * dw + x as usize * s]
    }

    pub fn put(&mut self, x: i32, y: i32, c: Color) {
        self.put_raw(x, y, c.argb());
    }

    /// Store a premultiplied ARGB value as is, in every device pixel of
    /// logical (x, y).
    pub fn put_raw(&mut self, x: i32, y: i32, v: u32) {
        if self.scale > 1 {
            self.fill_raw(Rect::new(x, y, 1, 1), v);
        } else if self.area().contains(x, y) {
            self.pixels[(y as u32 * self.width + x as u32) as usize] = v;
        }
    }

    /// Paint a pixel map: `rows` of characters, one cell of `s` x `s`
    /// device pixels each from (`x`, `y`), in whatever colour `ink` gives
    /// a character; None leaves the cell alone.
    pub fn paint_map(
        &mut self,
        x: i32,
        y: i32,
        s: i32,
        rows: &[&str],
        ink: impl Fn(char) -> Option<Color>,
    ) {
        let s = s.max(1);
        for (row, line) in rows.iter().enumerate() {
            for (col, ch) in line.chars().enumerate() {
                if let Some(color) = ink(ch) {
                    let cell = Rect::new(x + col as i32 * s, y + row as i32 * s, s, s);
                    self.fill_rect(cell, color);
                }
            }
        }
    }

    pub fn fill_rect(&mut self, r: Rect, c: Color) {
        self.fill_raw(r, c.argb());
    }

    pub fn clear_rect(&mut self, r: Rect) {
        self.fill_raw(r, 0);
    }

    /// Turn each pixel of `r` into its colour's complement, opaque: white goes black, a black
    /// stem white. A translucent pixel is read as over black.
    pub fn invert_rect(&mut self, r: Rect) {
        let r = self.device_area(r);
        let dw = self.device_size().0 as usize;
        for y in r.y..r.bottom() {
            let row = y as usize * dw;
            for p in &mut self.pixels[row + r.x as usize..row + r.right() as usize] {
                *p = 0xFF00_0000 | (!*p & 0x00FF_FFFF);
            }
        }
    }

    fn fill_raw(&mut self, r: Rect, v: u32) {
        let r = self.device_area(r);
        if r.is_empty() {
            return;
        }
        crate::pins::filled(r);
        let dw = self.device_size().0 as usize;
        for y in r.y..r.bottom() {
            let row = y as usize * dw;
            self.pixels[row + r.x as usize..row + r.right() as usize].fill(v);
        }
    }
}
