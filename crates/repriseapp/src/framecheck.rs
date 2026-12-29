//! Drives a program's window in its tests as the host does, and compares each frame that draws less
//! than the window with the whole window drawn afresh.

use reprisekit::pins::filled_px;
use reprisekit::raster::{Canvas, Order, Rect, Scrolled, Subpixel, Target, Turn};
use reprisekit::textedit::keysym;

use crate::changed::SlotChanged;
use crate::draw::{
    Stale, changed_rects, copy_pixels, copy_rects, last_frame, stale_copy, surface_damage,
};
use crate::layer::{self, parts_in};
use crate::motion::{self, Drawn, FrameStart, Moving, Only, Sides, SlotMotion};
use crate::{App, Ctx, Event, KeyInput, MAIN, PointerInput, WinId};

#[derive(Clone, Debug, PartialEq)]
pub enum Frame {
    None,
    Whole,
    /// These areas alone, and how many device px they filled.
    Parts(Vec<Rect>, u64),
    /// The same once the window's px moved.
    Scrolled(Scrolled, Vec<Rect>, u64),
}

/// Window `win` of a program, `ctx.size` large, with the frame it shows.
pub struct FrameCheck {
    win: WinId,
    shown: Canvas,
    last: Drawn,
    dirty: bool,
    changed: SlotChanged,
    surface: Surface,
    fraction: Option<f64>,
    layer: Option<ShownLayer>,
}

struct ShownLayer {
    at: Rect,
    key: Option<u64>,
    canvas: Canvas,
}

impl FrameCheck {
    pub fn new(app: &mut dyn App, win: WinId, target: Target, ctx: &mut Ctx) -> FrameCheck {
        FrameCheck::with(app, win, target, None, ctx)
    }

    /// At an output scale of `d`, with the program's layer at a fraction.
    pub fn at_scale(app: &mut dyn App, win: WinId, d: f64, ctx: &mut Ctx) -> FrameCheck {
        let fraction = (d.fract() != 0.0).then_some(d);
        app.follow_fraction(win, fraction);
        FrameCheck::with(app, win, Target::plain(d.ceil() as i32), fraction, ctx)
    }

    fn with(
        app: &mut dyn App,
        win: WinId,
        target: Target,
        fraction: Option<f64>,
        ctx: &mut Ctx,
    ) -> FrameCheck {
        let shown = Canvas::with_target(ctx.size.0 as u32, ctx.size.1 as u32, target);
        let mut check = FrameCheck {
            win,
            shown,
            last: Drawn::default(),
            dirty: false,
            changed: SlotChanged::default(),
            surface: Surface::default(),
            fraction,
            layer: None,
        };
        check.frame(app, None, ctx);
        check
    }

    pub fn shown(&self) -> &Canvas {
        &self.shown
    }

    /// The window's next frame shows what the reply asks for.
    pub fn hear(&mut self, app: &mut dyn App, ev: Event, ctx: &mut Ctx) {
        self.changed.heard(crate::deliver::quiet(&ev));
        let reply = app.event(self.win, ev, ctx);
        if reply.names() {
            self.changed.named();
        }
        if let Some(by) = reply.scrolled {
            self.changed.scroll(by);
        }
        self.changed.add(reply.changed);
        self.dirty |= reply.redraw || reply.redraw_all;
    }

    /// Has the program take `ev` and the window draw what it now owes. Panics when the window then
    /// differs from one drawn whole, also after a reply that asks for nothing.
    pub fn event(&mut self, app: &mut dyn App, ev: Event, ctx: &mut Ctx) -> Frame {
        let what = format!("{ev:?}");
        self.hear(app, ev, ctx);
        let frame = match self.dirty || !self.changed.is_empty() {
            true => {
                let due = self.changed.due(&mut self.dirty);
                self.frame(app, due.only(), ctx)
            }
            false => Frame::None,
        };
        self.compare(app, &format!("{what}, {frame:?}"), ctx);
        frame
    }

    fn frame(&mut self, app: &mut dyn App, only: Option<Only>, ctx: &mut Ctx) -> Frame {
        let start = SlotMotion::default().start(true, false, only, &self.last, ctx.size);
        if start == FrameStart::Clear {
            self.shown.pixels.fill(0);
        }
        let (win, c, last) = (self.win, &mut self.shown, &self.last);
        let ((drawn, _, start), px) =
            filled_px(|| motion::paint(c, start, last, |c| draw(app, win, c, ctx)));
        self.last = drawn;
        self.changed.drawn();
        self.surface.show(&self.shown, &start);
        self.show_layer(app, start.areas(), ctx);
        match start {
            FrameStart::Redraw(areas) => Frame::Parts(areas, px),
            FrameStart::Scroll(by, areas) => Frame::Scrolled(by, areas, px),
            _ => Frame::Whole,
        }
    }

    fn show_layer(&mut self, app: &mut dyn App, areas: Option<&[Rect]>, ctx: &Ctx) {
        let was = self.layer.take();
        let Some((d, at)) = self.fraction.zip(app.layer(self.win)) else {
            return;
        };
        let key = app.layer_key(self.win, ctx);
        let was = was.filter(|l| l.at == at && key.is_some());
        if was.as_ref().is_some_and(|l| l.key == key) {
            self.layer = was;
            return;
        }
        let parts = was.as_ref().zip(areas).map(|(_, areas)| parts_in(areas, at, d));
        let mut canvas = was.map_or_else(|| Canvas::new(0, 0), |l| l.canvas);
        let device = at.scaled_by(d);
        let draw = |c: &mut Canvas| app.draw_layer(self.win, c, ctx);
        layer::paint(&mut canvas, (device.width, device.height), parts, draw);
        self.layer = Some(ShownLayer { at, key, canvas });
    }

    /// Panics when the window differs from one drawn whole. Returns the px a whole frame fills.
    fn compare(&self, app: &mut dyn App, what: &str, ctx: &mut Ctx) -> u64 {
        let target = self.shown.target();
        let mut whole = Canvas::with_target(self.shown.width, self.shown.height, target);
        let ((told, _), px) = filled_px(|| draw(app, self.win, &mut whole, ctx));
        assert!(
            self.shown.pixels == whole.pixels,
            "{what} at {target:?}: the window differs from a whole frame in {:?}",
            self.shown.differing_rect(&whole)
        );
        assert_eq!(self.last, told, "{what} at {target:?}: what the host knows");
        let whole = bytes(&whole.pixels);
        let Surface { buffers, attached, screen, .. } = &self.surface;
        assert!(
            buffers[*attached] == whole,
            "{what} at {target:?}: buffer {attached} lags the window"
        );
        assert!(*screen == whole, "{what} at {target:?}: a change lies outside the damage");
        if let Some(l) = &self.layer {
            let mut fresh = Canvas::new(l.canvas.width, l.canvas.height);
            app.draw_layer(self.win, &mut fresh, ctx);
            assert!(
                l.canvas.pixels == fresh.pixels,
                "{what} at {:?}: the layer differs from a whole draw in {:?}",
                self.fraction,
                l.canvas.differing_rect(&fresh)
            );
        }
        px
    }
}

/// The buffers of a window and what the compositor shows of them. It holds on to one buffer for
/// some frames in a row, so the other one falls behind by them all.
#[derive(Default)]
struct Surface {
    buffers: [Vec<u8>; 2],
    stale: [Stale; 2],
    attached: usize,
    frames: usize,
    screen: Vec<u8>,
}

impl Surface {
    /// Frames in a row that go into one buffer.
    const HELD: usize = 3;

    /// Copies and damages as the host does.
    fn show(&mut self, canvas: &Canvas, start: &FrameStart) {
        let width = canvas.device_size().0 as usize;
        let k = self.frames / Self::HELD % 2;
        let made = self.buffers[k].is_empty();
        let last = last_frame(self.attached, (k, made), self.frames > 0, false);
        let damage = surface_damage(start.damage(), start.keeps_pixels(), canvas.scale(), || {
            changed_rects(&self.buffers[last?], &canvas.pixels, width)
        });
        let size = canvas.pixels.len() * 4;
        self.buffers[k].resize(size, 0);
        self.screen.resize(size, 0);
        let copy = stale_copy(&mut self.stale, k, made, damage.clone());
        copy_rects(&mut self.buffers[k], &canvas.pixels, width, copy.as_deref());
        copy_rects(&mut self.screen, &canvas.pixels, width, damage.as_deref());
        self.attached = k;
        self.frames += 1;
    }
}

fn bytes(pixels: &[u32]) -> Vec<u8> {
    let mut bytes = vec![0; pixels.len() * 4];
    copy_pixels(&mut bytes, pixels);
    bytes
}

fn draw(app: &mut dyn App, win: WinId, c: &mut Canvas, ctx: &mut Ctx) -> (Drawn, Moving) {
    app.follow_scale(win, c.scale(), ctx);
    c.set_caret_on(ctx.caret_on);
    ctx.at_scale(c.scale(), |ctx| crate::draw_window(app, win, c, ctx));
    c.take_tip();
    c.take_offer();
    c.take_damage();
    let drawn = Drawn {
        spot: c.take_spot(),
        tip: None,
        caret: c.take_caret(),
        sides: Sides { glass_top: c.take_glass_top(), ..Sides::default() },
    };
    (drawn, Moving::take(c))
}

/// Cuts property sheet `win` short; panics unless its program asks for a window wider by the bar.
/// `ctx` keeps the short size.
pub fn check_bar_room_for_tests(app: &mut dyn App, win: WinId, ctx: &mut Ctx) {
    let asked = |app: &dyn App, ctx: &Ctx| match win {
        MAIN => app.initial_size(ctx),
        _ => app.children(ctx).into_iter().find(|c| c.id == win).expect("its window").size,
    };
    let (w, h) = asked(app, ctx);
    (ctx.size, ctx.at_pick) = ((w, h - 40), true);
    app.event(win, Event::Resized, ctx);
    assert_eq!(asked(app, ctx), (w + ctx.forms().controls().scroll, h));
}

/// Blinks the caret off and on as the host does; panics when a frame differs from the whole window
/// drawn afresh. Returns the device px a whole frame fills at scale 1, and a blink.
pub fn check_blink_for_tests(app: &mut dyn App, win: WinId, ctx: &mut Ctx) -> (u64, u64) {
    let mut filled = (0, 0);
    for target in [
        Target::plain(2),
        Target::client(Subpixel::Rgb, Order::Rgb, Turn::Normal, 1.0),
        Target::plain(1),
    ] {
        ctx.caret_on = true;
        let mut w = FrameCheck::new(app, win, target, ctx);
        let caret = w.last.caret.expect("the focused field reports its caret");
        let shown = w.shown.pixels.clone();
        for on in [false, true] {
            ctx.caret_on = on;
            let reply = app.event(win, Event::Blink, ctx);
            assert!(reply.redraw, "the program answers the blink");
            let Frame::Parts(areas, blink) = w.frame(app, Some(Only::Rects(&[caret])), ctx) else {
                panic!("{target:?}: only the caret changed");
            };
            assert_eq!(areas, [caret]);
            let whole = w.compare(app, &format!("a blink in {caret:?}, caret {on}"), ctx);
            assert_eq!(w.shown.pixels == shown, on, "{target:?}: the caret blinks");
            filled = (whole, blink);
        }
    }
    filled
}

/// Picks the list row at (`x`, `y`) and the next one and turns the wheel over them; panics when a
/// frame differs from the whole window drawn afresh. How many frames moved what they keep.
pub fn check_wheel_for_tests(
    app: &mut dyn App,
    win: WinId,
    (x, y): (i32, i32),
    ctx: &mut Ctx,
) -> usize {
    let (button, mods) = (crate::BTN_LEFT, Default::default());
    let hover = |y| Event::Pointer(PointerInput::Motion { x: x + 9, y });
    let turn = |notches: i32| {
        let (v120, rows) = ((0, 120 * notches), 3 * notches);
        let wheel = PointerInput::Wheel { x, y, v120, lines: (0, rows), mods };
        [wheel, PointerInput::Scroll { x, y, rows }].map(Event::Pointer)
    };
    let mut moved = 0;
    // 2 draws as 1.5 does. The presses lie too far apart for a double click.
    for (time, fraction) in [(0, 1.0), (60_000, 1.5)] {
        let target = Target::client(Subpixel::Rgb, Order::Rgb, Turn::Normal, fraction);
        let mut w = FrameCheck::new(app, win, target, ctx);
        let picks = [
            Event::Pointer(PointerInput::Press { x, y, button, time, mods }),
            Event::Pointer(PointerInput::Release { x, y, button, mods }),
            Event::Key(KeyInput::pressed(keysym::DOWN, None, mods)),
        ];
        for ev in turn(4).into_iter().chain(picks) {
            w.event(app, ev, ctx);
        }
        for (i, notches) in [1, 1, -1, 2, -3, -1, -2, 1, 2, 60, -1, 1, -60].into_iter().enumerate()
        {
            let [wheel, scroll] = turn(notches);
            w.event(app, hover(y + 20 * (i as i32 % 3)), ctx);
            w.event(app, wheel, ctx);
            let frame = w.event(app, scroll, ctx);
            moved += usize::from(matches!(frame, Frame::Scrolled(..)));
        }
        // Two scrolls in one frame, then home.
        let [wheel, scroll] = turn(1);
        for ev in turn(1).into_iter().chain([hover(y + 40), wheel]) {
            w.hear(app, ev, ctx);
        }
        for ev in std::iter::once(scroll).chain(turn(-60)) {
            w.event(app, ev, ctx);
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MAIN, Reply};
    use reprisekit::textedit::{Caret, TextEdit};

    const FIELDS: [Rect; 3] =
        [Rect::new(100, 60, 600, 24), Rect::new(100, 400, 600, 24), Rect::new(100, 700, 600, 24)];

    /// Three fields far apart. Down takes the caret to the next one and names what `names` makes of
    /// both, and the one under the pointer lights.
    struct Fields {
        texts: [TextEdit; 3],
        at: usize,
        hot: Option<usize>,
        names: fn(Rect, Rect) -> Vec<Rect>,
    }

    impl App for Fields {
        fn title(&self) -> String {
            String::new()
        }
        fn app_id(&self) -> String {
            String::new()
        }
        fn initial_size(&self, _ctx: &Ctx) -> (i32, i32) {
            (1000, 800)
        }
        fn event(&mut self, _: WinId, ev: Event, _: &mut Ctx) -> Reply {
            match ev {
                Event::Pasted(text) => {
                    self.texts[self.at].paste(&text, &[]);
                    Reply::changed(vec![FIELDS[self.at]])
                }
                Event::Key(_) => {
                    let was = self.at;
                    self.at = (was + 1) % 3;
                    Reply::changed((self.names)(FIELDS[was], FIELDS[self.at]))
                }
                Event::Pointer(PointerInput::Motion { x, y }) => {
                    let hot = FIELDS.iter().position(|f| f.contains(x, y));
                    let was = std::mem::replace(&mut self.hot, hot);
                    let lit = [was, hot].into_iter().flatten().filter(|_| was != hot);
                    Reply::changed(lit.map(|i| FIELDS[i]).collect())
                }
                Event::Wake => {
                    self.texts[2].paste("landed", &[]);
                    Reply::none()
                }
                _ => Reply::redraw(),
            }
        }
        fn draw(&mut self, _: WinId, c: &mut Canvas, ctx: &Ctx) {
            let cs = &ctx.theme.colors;
            c.fill_rect(c.bounds(), cs.button_face);
            for (i, (edit, r)) in self.texts.iter().zip(FIELDS).enumerate() {
                let hot = self.hot == Some(i);
                c.fill_rect(r, if hot { cs.menu } else { cs.window });
                let caret = Caret::new(i == self.at, ctx.caret_on);
                let (px, paint) = (ctx.theme.fonts.size_px, ctx.theme.paint());
                reprisekit::paint::draw_edit(c, &ctx.text, edit, r, px, &paint, caret, 0);
            }
        }
    }

    impl crate::Extended for Fields {}

    fn fields(names: fn(Rect, Rect) -> Vec<Rect>) -> (Fields, Ctx) {
        let text = || TextEdit::new("name", false);
        let app = Fields { texts: [text(), text(), text()], at: 0, hot: None, names };
        let mut ctx = Ctx::new(
            reprisekit::theme::Theme::default(),
            std::rc::Rc::new(reprisekit::text::TextRenderer::stub(11, |_| 6)),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            crate::waker(),
        );
        ctx.size = app.initial_size(&ctx);
        (app, ctx)
    }

    fn typed() -> Event {
        Event::Pasted("ab".into())
    }

    fn down() -> Event {
        Event::Key(KeyInput::pressed(keysym::DOWN, None, Default::default()))
    }

    fn over(field: usize) -> Event {
        let r = FIELDS[field];
        Event::Pointer(PointerInput::Motion { x: r.x + 300, y: r.y + 5 })
    }

    fn parts(frame: Frame) -> Vec<Rect> {
        match frame {
            Frame::Parts(areas, _) => areas,
            frame => panic!("{frame:?} for a part of the window"),
        }
    }

    #[test]
    fn a_caret_that_moves_inside_the_named_rects_draws_them_alone() {
        for scale in [1, 2] {
            let (mut app, mut ctx) = fields(|was, now| vec![was, now]);
            let mut w = FrameCheck::new(&mut app, MAIN, Target::plain(scale), &mut ctx);
            for field in [0, 1, 2, 0] {
                let told = w.last.clone();
                let frame = w.event(&mut app, typed(), &mut ctx);
                assert_eq!(parts(frame), [FIELDS[field]]);
                assert!(w.last.caret != told.caret && w.last.spot != told.spot);

                let mut both = parts(w.event(&mut app, down(), &mut ctx));
                both.sort_by_key(|r| r.y);
                let mut named = [FIELDS[field], FIELDS[app.at]];
                named.sort_by_key(|r| r.y);
                assert_eq!(both, named);
            }
        }
    }

    #[test]
    fn a_caret_that_leaves_the_named_rects_draws_the_window() {
        let one_of: [fn(Rect, Rect) -> Vec<Rect>; 2] = [|was, _| vec![was], |_, now| vec![now]];
        for names in one_of {
            let (mut app, mut ctx) = fields(names);
            let mut w = FrameCheck::new(&mut app, MAIN, Target::plain(1), &mut ctx);
            assert_eq!(w.event(&mut app, down(), &mut ctx), Frame::Whole);
        }
    }

    #[test]
    fn a_frame_shows_all_the_events_before_it() {
        let (mut app, mut ctx) = fields(|was, now| vec![was, now]);
        let mut w = FrameCheck::new(&mut app, MAIN, Target::plain(1), &mut ctx);
        w.hear(&mut app, over(1), &mut ctx);
        let areas = parts(w.event(&mut app, over(2), &mut ctx));
        assert_eq!(areas, [FIELDS[1], FIELDS[2]]);
        w.hear(&mut app, typed(), &mut ctx);
        let areas = parts(w.event(&mut app, over(1), &mut ctx));
        assert_eq!(areas, [FIELDS[0], FIELDS[2], FIELDS[1]]);

        w.hear(&mut app, over(0), &mut ctx);
        w.hear(&mut app, Event::Resized, &mut ctx);
        let frame = w.event(&mut app, over(2), &mut ctx);
        assert_eq!(frame, Frame::Whole, "a plain redraw between two hovers");
        w.hear(&mut app, Event::Wake, &mut ctx);
        let frame = w.event(&mut app, over(1), &mut ctx);
        assert_eq!(frame, Frame::Whole, "a change no answer named");
        let areas = parts(w.event(&mut app, over(0), &mut ctx));
        assert_eq!(areas, [FIELDS[1], FIELDS[0]], "all drawn again");
    }

    #[test]
    fn a_buffer_the_compositor_held_catches_up_on_every_frame_it_missed() {
        for scale in [1, 2] {
            let (mut app, mut ctx) = fields(|was, now| vec![was, now]);
            let mut w = FrameCheck::new(&mut app, MAIN, Target::plain(scale), &mut ctx);
            let mut used = [0, 0];
            for i in 0..6 * Surface::HELD {
                let ev = match i % 4 {
                    0 => typed(),
                    1 => down(),
                    n => over((i + n) % 3),
                };
                w.event(&mut app, ev, &mut ctx);
                used[w.surface.attached] += 1;
            }
            assert!(used.iter().all(|n| *n > Surface::HELD), "{used:?}");
        }
    }
}
