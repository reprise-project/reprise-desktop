//! Screen savers: what each one shows and how it moves, stepped by the host and drawn into a
//! canvas of any size.
//! Time moves in fixed steps of [`STEP_MS`], so a saver looks the same
//! whatever rate the host draws at: [`Saver::advance`] takes the
//! milliseconds that passed and runs as many steps as fit.

use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer};
use crate::theme::Color;

pub const STEP_MS: u64 = 33;
pub const PHOTO_FADE_MS: u64 = 1000;
pub const WORDMARK: &str = "Reprise";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Blank,
    Starfield,
    Mystify,
    Logo,
    Photos,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Blank,
        Kind::Starfield,
        Kind::Mystify,
        Kind::Logo,
        Kind::Photos,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Blank => "blank",
            Kind::Starfield => "starfield",
            Kind::Mystify => "mystify",
            Kind::Logo => "logo",
            Kind::Photos => "photos",
        }
    }

    pub fn label(self) -> String {
        match self {
            Kind::Blank => tr!("saver-blank"),
            Kind::Starfield => tr!("saver-starfield"),
            Kind::Mystify => tr!("saver-mystify"),
            Kind::Logo => tr!("saver-logo"),
            Kind::Photos => tr!("saver-photos"),
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        Kind::ALL
            .into_iter()
            .find(|k| k.name().eq_ignore_ascii_case(s.trim()))
    }

    pub fn animates(self) -> bool {
        matches!(self, Kind::Starfield | Kind::Mystify | Kind::Logo)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// 1 to 10: how fast Starfield, Mystify and the logo move; 5 is the
    /// usual pace.
    pub speed: u32,
    pub stars: u32,
    pub shapes: u32,
    /// Mystify and the logo: the colours change as they go (Mystify's
    /// slowly, the logo's at each bounce); off keeps the first ones.
    pub cycle_colors: bool,
    pub photo_seconds: u32,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            speed: 5,
            stars: 200,
            shapes: 2,
            cycle_colors: true,
            photo_seconds: 10,
        }
    }
}

impl Options {
    pub const SPEED: (u32, u32) = (1, 10);
    pub const STARS: (u32, u32) = (10, 1000);
    pub const SHAPES: (u32, u32) = (1, 4);
    pub const PHOTO_SECONDS: (u32, u32) = (3, 600);

    pub fn clamped(&self) -> Options {
        let c = |v: u32, (lo, hi): (u32, u32)| v.clamp(lo, hi);
        Options {
            speed: c(self.speed, Self::SPEED),
            stars: c(self.stars, Self::STARS),
            shapes: c(self.shapes, Self::SHAPES),
            cycle_colors: self.cycle_colors,
            photo_seconds: c(self.photo_seconds, Self::PHOTO_SECONDS),
        }
    }

    fn pace(&self) -> f32 {
        self.speed as f32 / 5.0
    }
}

/// xorshift32: the savers' randomness, the same for the same seed.
#[derive(Clone, Debug)]
pub(crate) struct Rng(u32);

impl Rng {
    pub(crate) fn new(seed: u32) -> Rng {
        Rng(seed.max(1))
    }

    pub(crate) fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    pub(crate) fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (self.next() >> 8) as f32 / (1u32 << 24) as f32 * (hi - lo)
    }
}

/// A star: where it points from the middle (`x`, `y` in -1..1) and how
/// far off it is (`z`, 1 far to 0 at the eye).
#[derive(Clone, Debug)]
struct Star {
    x: f32,
    y: f32,
    z: f32,
}

const TRAIL: usize = 5;
const TRAIL_GAP: usize = 3;

#[derive(Clone, Debug)]
struct Shape {
    at: [(f32, f32); 4],
    vel: [(f32, f32); 4],
    hue: f32,
    history: Vec<[(f32, f32); 4]>,
}

/// A bar from `from` to `to`, `width` wide, squared off half a width past each end: a star is a
/// bar of no length, a square centred on its spot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub width: f32,
    pub color: Color,
}

/// [`Saver::marks`]: a star or line is one unit wide per this many units of height, at least 1.
const MARK_UNIT_PER: f32 = 540.0;

/// The no-pictures line's grey.
const NOTE_INK: Color = Color::rgb(0xC0, 0xC0, 0xC0);

const LOGO_COLORS: [Color; 6] = [
    Color::rgb(0xFF, 0xFF, 0xFF),
    Color::rgb(0x40, 0xC0, 0xFF),
    Color::rgb(0xFF, 0x60, 0x60),
    Color::rgb(0x60, 0xFF, 0x60),
    Color::rgb(0xFF, 0xD0, 0x40),
    Color::rgb(0xD0, 0x70, 0xFF),
];

#[derive(Clone, Debug, Default)]
struct Photos {
    shown: Option<Canvas>,
    incoming: Option<Canvas>,
    fade_ms: u64,
    held_ms: u64,
    asked: bool,
    /// The last round brought no picture ([`Saver::photo_missed`]): the next waits a hold.
    missed: bool,
    /// The line saying why there is no picture, in device px ([`Saver::no_photos`],
    /// [`Saver::no_heic_decoder`]).
    note: Option<Canvas>,
}

impl Photos {
    fn pass(&mut self, ms: u64) {
        if self.incoming.is_some() {
            self.fade_ms += ms;
            if self.fade_ms >= PHOTO_FADE_MS {
                self.shown = self.incoming.take();
                self.fade_ms = 0;
                self.held_ms = 0;
            }
        } else if (self.shown.is_some() || self.missed) && !self.asked {
            self.held_ms += ms;
        }
    }
}

#[derive(Clone, Debug)]
enum Scene {
    Blank,
    Stars(Vec<Star>),
    Shapes(Vec<Shape>),
    Logo {
        word: Canvas,
        at: (f32, f32),
        vel: (f32, f32),
        color: usize,
    },
    Photos(Box<Photos>),
}

#[derive(Clone, Debug)]
pub struct Saver {
    pub kind: Kind,
    opts: Options,
    w: u32,
    h: u32,
    rng: Rng,
    scene: Scene,
    carry: u64,
    scale: i32,
}

impl Saver {
    pub fn new(
        kind: Kind,
        opts: &Options,
        w: u32,
        h: u32,
        seed: u32,
        text: &TextRenderer,
    ) -> Saver {
        let opts = opts.clamped();
        let (w, h) = (w.max(1), h.max(1));
        let mut rng = Rng::new(seed);
        let scene = match kind {
            Kind::Blank => Scene::Blank,
            Kind::Starfield => Scene::Stars(
                (0..opts.stars)
                    .map(|_| {
                        let z = rng.range(0.05, 1.0);
                        let (sx, sy) = (w as f32 / 2.0, h as f32 / 2.0);
                        let k = w.max(h) as f32 * 0.25 / z;
                        Star {
                            x: rng.range(-sx, sx) / k,
                            y: rng.range(-sy, sy) / k,
                            z,
                        }
                    })
                    .collect(),
            ),
            Kind::Mystify => {
                let step = w.min(h) as f32 / 180.0 * opts.pace();
                Scene::Shapes(
                    (0..opts.shapes)
                        .map(|i| {
                            let mut corner =
                                || (rng.range(0.0, w as f32), rng.range(0.0, h as f32));
                            let at = [corner(), corner(), corner(), corner()];
                            let mut heading = || {
                                let sx = if rng.next() & 1 == 0 { 1.0 } else { -1.0 };
                                let sy = if rng.next() & 1 == 0 { 1.0 } else { -1.0 };
                                (
                                    sx * rng.range(0.5, 1.5) * step,
                                    sy * rng.range(0.5, 1.5) * step,
                                )
                            };
                            let vel = [heading(), heading(), heading(), heading()];
                            Shape {
                                at,
                                vel,
                                hue: i as f32 * 360.0 / opts.shapes as f32,
                                history: Vec::new(),
                            }
                        })
                        .collect(),
                )
            }
            Kind::Logo => {
                let word = wordmark(text, logo_size(h), 1);
                let x = rng.range(0.0, (w as f32 - word.width as f32).max(0.0));
                let y = rng.range(0.0, (h as f32 - word.height as f32).max(0.0));
                let v = w.min(h) as f32 / 150.0 * opts.pace();
                Scene::Logo {
                    word,
                    at: (x, y),
                    vel: (v, v * 0.75),
                    color: 0,
                }
            }
            Kind::Photos => Scene::Photos(Box::default()),
        };
        Saver {
            kind,
            opts,
            w,
            h,
            rng,
            scene,
            carry: 0,
            scale: 1,
        }
    }

    /// This saver for a host showing it at `scale` device pixels a unit: [`Saver::logo`] is drawn
    /// that much larger and Photos asks for pictures that much larger. Positions stay in units.
    pub fn at_scale(mut self, text: &TextRenderer, scale: i32) -> Saver {
        self.scale = scale.max(1);
        if let Scene::Logo { word, .. } = &mut self.scene {
            *word = wordmark(text, logo_size(self.h), self.scale);
        }
        self
    }

    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    pub fn scale(&self) -> i32 {
        self.scale
    }

    pub fn advance(&mut self, ms: u64) {
        // Photos counts its hold whole: the host sleeps through it in one wait.
        if let Scene::Photos(p) = &mut self.scene {
            p.pass(ms);
            return;
        }
        self.carry += ms;
        // A host that stalled for long (a suspend) skips ahead rather
        // than replaying every step.
        let steps = (self.carry / STEP_MS).min(60);
        self.carry %= STEP_MS;
        for _ in 0..steps {
            self.step();
        }
    }

    pub fn step(&mut self) {
        let (w, h) = (self.w as f32, self.h as f32);
        let pace = self.opts.pace();
        let cycle = self.opts.cycle_colors;
        let rng = &mut self.rng;
        match &mut self.scene {
            Scene::Blank => {}
            Scene::Stars(stars) => {
                for s in stars {
                    s.z -= 0.012 * pace;
                    let (px, py) = project(s, w, h);
                    if s.z <= 0.02 || px < 0.0 || py < 0.0 || px >= w || py >= h {
                        *s = Star {
                            x: rng.range(-1.0, 1.0),
                            y: rng.range(-1.0, 1.0),
                            z: 1.0,
                        };
                    }
                }
            }
            Scene::Shapes(shapes) => {
                for s in shapes {
                    s.history.insert(0, s.at);
                    s.history.truncate(TRAIL * TRAIL_GAP);
                    for (p, v) in s.at.iter_mut().zip(s.vel.iter_mut()) {
                        p.0 += v.0;
                        p.1 += v.1;
                        if p.0 < 0.0 || p.0 >= w {
                            v.0 = -v.0;
                            p.0 = p.0.clamp(0.0, w - 1.0);
                        }
                        if p.1 < 0.0 || p.1 >= h {
                            v.1 = -v.1;
                            p.1 = p.1.clamp(0.0, h - 1.0);
                        }
                    }
                    if cycle {
                        s.hue = (s.hue + 0.6) % 360.0;
                    }
                }
            }
            Scene::Logo {
                word,
                at,
                vel,
                color,
            } => {
                let s = self.scale as u32;
                let (ww, wh) = ((word.width / s) as f32, (word.height / s) as f32);
                at.0 += vel.0;
                at.1 += vel.1;
                let mut bounced = false;
                if at.0 < 0.0 || at.0 + ww > w {
                    vel.0 = -vel.0;
                    at.0 = at.0.clamp(0.0, (w - ww).max(0.0));
                    bounced = true;
                }
                if at.1 < 0.0 || at.1 + wh > h {
                    vel.1 = -vel.1;
                    at.1 = at.1.clamp(0.0, (h - wh).max(0.0));
                    bounced = true;
                }
                if bounced && cycle {
                    *color = (*color + 1) % LOGO_COLORS.len();
                }
            }
            Scene::Photos(p) => p.pass(STEP_MS),
        }
    }

    pub fn take_photo_request(&mut self) -> bool {
        let photo_ms = self.opts.photo_seconds as u64 * 1000;
        let Scene::Photos(p) = &mut self.scene else {
            return false;
        };
        let first = p.shown.is_none() && !p.missed;
        let due = p.incoming.is_none() && (first || p.held_ms >= photo_ms);
        if due && !p.asked {
            p.asked = true;
            return true;
        }
        false
    }

    pub fn push_photo(&mut self, picture: Canvas) {
        if let Scene::Photos(p) = &mut self.scene {
            p.incoming = Some(picture);
            p.fade_ms = 0;
            p.asked = false;
            p.missed = false;
            p.note = None;
        }
    }

    /// The picture asked for came and its host shows it as a buffer of its own: only its fade and
    /// hold run here, and [`Saver::draw`] leaves it out.
    pub fn photo_shown_by_host(&mut self) {
        self.push_photo(Canvas::new(0, 0));
    }

    /// The picture asked for did not come (none decoded, or the folder is empty): the next is
    /// asked for one hold later, whether or not a picture is up.
    pub fn photo_missed(&mut self) {
        if let Scene::Photos(p) = &mut self.scene {
            p.asked = false;
            p.missed = true;
            p.held_ms = 0;
        }
    }

    /// Photos found no pictures in `folder` (None when there is no Pictures folder either): the
    /// saver says so in one grey line in the middle instead of staying black.
    pub fn no_photos(&mut self, text: &TextRenderer, folder: Option<&str>) {
        let line = match folder {
            Some(f) => tr!("saver-no-pictures-in", folder = f),
            None => tr!("saver-no-pictures"),
        };
        self.say(text, &line);
    }

    /// Photos found HEICs alone and their decoder, an optional library, is not installed: the line
    /// says what to install.
    pub fn no_heic_decoder(&mut self, text: &TextRenderer) {
        self.say(text, &tr!("saver-no-heic-decoder"));
    }

    fn say(&mut self, text: &TextRenderer, line: &str) {
        let size = note_size(self.w.min(self.h));
        let note = line_canvas(text, line, size, self.w as i32, self.scale);
        if let Scene::Photos(p) = &mut self.scene {
            p.note = Some(note);
        }
    }

    /// The line [`Saver::no_photos`] or [`Saver::no_heic_decoder`] set, in device px at
    /// [`Saver::scale`]; the compositor shows it as one buffer at [`Saver::note_at`].
    pub fn note(&self) -> Option<&Canvas> {
        match &self.scene {
            Scene::Photos(p) => p.note.as_ref(),
            _ => None,
        }
    }

    /// Where [`Saver::note`] sits, in units: centred.
    pub fn note_at(&self) -> Option<(i32, i32)> {
        let n = self.note()?;
        let s = self.scale;
        let (w, h) = (n.width as i32 / s, n.height as i32 / s);
        Some(((self.w as i32 - w) / 2, (self.h as i32 - h) / 2))
    }

    /// Photos: how far the picture fading in is, 0 to 1; None while none
    /// fades. The compositor shows the pictures as two buffers and moves
    /// only the upper one's opacity.
    pub fn photo_fade(&self) -> Option<f32> {
        let Scene::Photos(p) = &self.scene else {
            return None;
        };
        p.incoming
            .as_ref()
            .map(|_| (p.fade_ms as f32 / PHOTO_FADE_MS as f32).min(1.0))
    }

    pub fn photo_wait_ms(&self) -> Option<u64> {
        let Scene::Photos(p) = &self.scene else {
            return None;
        };
        if p.incoming.is_some() {
            return Some(STEP_MS);
        }
        let photo_ms = self.opts.photo_seconds as u64 * 1000;
        ((p.shown.is_some() || p.missed) && !p.asked)
            .then(|| photo_ms.saturating_sub(p.held_ms).max(STEP_MS))
    }

    /// The logo: its wordmark in its colour, on black, in device pixels at [`Saver::scale`]. The
    /// compositor moves one buffer to [`Saver::logo_at`] and uploads the word again only when
    /// [`Saver::logo_color`] changes.
    pub fn logo(&self) -> Option<Canvas> {
        match &self.scene {
            Scene::Logo { word, color, .. } => Some(tint(word, LOGO_COLORS[*color])),
            _ => None,
        }
    }

    pub fn logo_at(&self) -> Option<(i32, i32)> {
        match &self.scene {
            Scene::Logo { at, .. } => Some((at.0 as i32, at.1 as i32)),
            _ => None,
        }
    }

    pub fn logo_color(&self) -> Option<usize> {
        match &self.scene {
            Scene::Logo { color, .. } => Some(*color),
            _ => None,
        }
    }

    /// Starfield and Mystify as strokes for a GPU host, in the saver's units, bottom first: a star
    /// is a square on its spot, a Mystify edge a bar between two corners. Other savers have none.
    pub fn marks(&self) -> Vec<Mark> {
        let (w, h) = (self.w as f32, self.h as f32);
        let unit = (h / MARK_UNIT_PER).max(1.0);
        match &self.scene {
            Scene::Stars(stars) => stars
                .iter()
                .map(|s| {
                    let at = project(s, w, h);
                    Mark {
                        from: at,
                        to: at,
                        width: if near(s) { unit * 2.0 } else { unit },
                        color: star_color(s),
                    }
                })
                .collect(),
            Scene::Shapes(shapes) => shapes
                .iter()
                .flat_map(|s| {
                    let color = hue_color(s.hue);
                    outlines(s).flat_map(move |o| {
                        (0..4).map(move |i| Mark {
                            from: o[i],
                            to: o[(i + 1) % 4],
                            width: unit,
                            color,
                        })
                    })
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn draw(&self, canvas: &mut Canvas) {
        let all = canvas.bounds();
        canvas.fill_rect(all, Color::rgb(0, 0, 0));
        let (w, h) = (self.w as f32, self.h as f32);
        match &self.scene {
            Scene::Blank => {}
            Scene::Stars(stars) => {
                let unit = (self.h / 300).max(1) as i32;
                for s in stars {
                    let (px, py) = project(s, w, h);
                    let size = if near(s) { unit * 2 } else { unit };
                    canvas.fill_rect(Rect::new(px as i32, py as i32, size, size), star_color(s));
                }
            }
            Scene::Shapes(shapes) => {
                let unit = (self.h / 400).max(1) as i32;
                for s in shapes {
                    let color = hue_color(s.hue);
                    for o in outlines(s) {
                        for i in 0..4 {
                            let (a, b) = (o[i], o[(i + 1) % 4]);
                            line(canvas, a, b, unit, color);
                        }
                    }
                }
            }
            Scene::Logo { .. } => {
                if let (Some(word), Some((x, y))) = (self.logo(), self.logo_at()) {
                    canvas.blit_canvas(x, y, &word);
                }
            }
            Scene::Photos(p) => {
                if let (Some(n), Some((x, y))) = (&p.note, self.note_at()) {
                    canvas.blit_canvas(x, y, n);
                }
                if let Some(c) = &p.shown {
                    canvas.blit_canvas(0, 0, c);
                }
                if let Some(next) = &p.incoming {
                    let level = (p.fade_ms as f32 / PHOTO_FADE_MS as f32).min(1.0);
                    if next.width == canvas.width && next.height == canvas.height {
                        canvas.mix(next, all, level);
                    }
                }
            }
        }
    }
}

fn near(s: &Star) -> bool {
    s.z < 0.3
}

fn star_color(s: &Star) -> Color {
    let level = ((1.0 - s.z) * 255.0).clamp(60.0, 255.0) as u8;
    Color::rgb(level, level, level)
}

/// A shape's outline now, then every `TRAIL_GAP`th one before it.
fn outlines(s: &Shape) -> impl Iterator<Item = &[(f32, f32); 4]> {
    std::iter::once(&s.at).chain(
        s.history
            .iter()
            .skip(TRAIL_GAP - 1)
            .step_by(TRAIL_GAP)
            .take(TRAIL - 1),
    )
}

fn project(s: &Star, w: f32, h: f32) -> (f32, f32) {
    let k = w.max(h) * 0.25;
    (w / 2.0 + s.x * k / s.z, h / 2.0 + s.y * k / s.z)
}

fn hue_color(hue: f32) -> Color {
    let h = (hue % 360.0) / 60.0;
    let x = ((1.0 - (h % 2.0 - 1.0).abs()) * 255.0) as u8;
    match h as u32 {
        0 => Color::rgb(255, x, 0),
        1 => Color::rgb(x, 255, 0),
        2 => Color::rgb(0, 255, x),
        3 => Color::rgb(0, x, 255),
        4 => Color::rgb(x, 0, 255),
        _ => Color::rgb(255, 0, x),
    }
}

fn line(canvas: &mut Canvas, a: (f32, f32), b: (f32, f32), unit: i32, color: Color) {
    let (mut x0, mut y0) = (a.0 as i32, a.1 as i32);
    let (x1, y1) = (b.0 as i32, b.1 as i32);
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        if unit == 1 {
            canvas.put(x0, y0, color);
        } else {
            canvas.fill_rect(Rect::new(x0, y0, unit, unit), color);
        }
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

fn logo_size(h: u32) -> u32 {
    (h / 9).max(8)
}

/// The no-pictures line's size on an output whose shorter side is `side` units.
fn note_size(side: u32) -> u32 {
    (side / 40).max(9)
}

/// `line` in grey at `size_px` in units, cut to `max_w` units with an ellipsis, drawn at `scale`
/// and returned as a canvas of its device pixels.
fn line_canvas(text: &TextRenderer, line: &str, size_px: u32, max_w: i32, scale: i32) -> Canvas {
    let pad = (size_px / 2) as i32;
    let room = (max_w - 2 * pad).max(1);
    let shown = text.ellipsize(line, room, false, size_px);
    let w = text
        .pinned(shown.lang)
        .measure(&shown.text, false, size_px)
        .min(room)
        + 2 * pad;
    let h = (size_px as i32 * 3 / 2) + 2 * pad;
    let mut c = Canvas::with_scale(w.max(1) as u32, h.max(1) as u32, scale);
    c.fill_rect(c.bounds(), Color::rgb(0, 0, 0));
    text.pinned(shown.lang).draw(
        &mut c,
        Rect::new(pad, pad, w - 2 * pad, h - 2 * pad),
        &shown.text,
        false,
        NOTE_INK,
        Align::Center,
        size_px,
    );
    let (dw, dh) = c.device_size();
    Canvas::from_pixels(dw, dh, c.pixels)
}

/// The wordmark at `size_px` in units, drawn at `scale` and returned as a canvas of its device pixels.
pub fn wordmark(text: &TextRenderer, size_px: u32, scale: i32) -> Canvas {
    let pad = (size_px / 4) as i32;
    let w = text.measure(WORDMARK, true, size_px) + 2 * pad;
    let h = (size_px as i32 * 3 / 2) + 2 * pad;
    let mut c = Canvas::with_scale(w.max(1) as u32, h.max(1) as u32, scale);
    c.fill_rect(c.bounds(), Color::rgb(0, 0, 0));
    text.draw(
        &mut c,
        Rect::new(pad, pad, w - 2 * pad, h - 2 * pad),
        WORDMARK,
        true,
        Color::rgb(0xFF, 0xFF, 0xFF),
        Align::Center,
        size_px,
    );
    let (dw, dh) = c.device_size();
    Canvas::from_pixels(dw, dh, c.pixels)
}

fn tint(white: &Canvas, color: Color) -> Canvas {
    let mut out = white.clone();
    let scale = |v: u32, c: u8| (v * c as u32 + 127) / 255;
    for p in &mut out.pixels {
        let v = *p & 0xFF;
        *p = 0xFF00_0000 | scale(v, color.r) << 16 | scale(v, color.g) << 8 | scale(v, color.b);
    }
    out
}

pub fn fit(src: &Canvas, w: u32, h: u32) -> Canvas {
    fit_from(src.width, src.height, w, h, |fw, fh| {
        src.resample_box(fw, fh)
    })
}

/// [`fit`] for a `sw` x `sh` picture that `scaled(fw, fh)` resamples, so a decoder reads its own buffer.
pub fn fit_from(
    sw: u32,
    sh: u32,
    w: u32,
    h: u32,
    scaled: impl FnOnce(u32, u32) -> Canvas,
) -> Canvas {
    let mut out = Canvas::new(w.max(1), h.max(1));
    out.fill_rect(out.bounds(), Color::rgb(0, 0, 0));
    if sw == 0 || sh == 0 {
        return out;
    }
    let (fw, fh) = fit_size(sw, sh, w, h);
    out.blit_canvas(
        (w as i32 - fw as i32) / 2,
        (h as i32 - fh as i32) / 2,
        &scaled(fw, fh),
    );
    out
}

/// The size a `sw` x `sh` picture takes fitted whole into `w` x `h`.
pub fn fit_size(sw: u32, sh: u32, w: u32, h: u32) -> (u32, u32) {
    let k = (w as f32 / sw.max(1) as f32).min(h as f32 / sh.max(1) as f32);
    (
        ((sw as f32 * k).round() as u32).clamp(1, w.max(1)),
        ((sh as f32 * k).round() as u32).clamp(1, h.max(1)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::FontConfig;

    const PREVIEW: (u32, u32) = (152, 112);

    fn text() -> TextRenderer {
        TextRenderer::load(&FontConfig::default())
    }

    fn run(kind: Kind, opts: &Options, steps: usize) -> (Saver, Canvas) {
        let mut s = Saver::new(kind, opts, PREVIEW.0, PREVIEW.1, 7, &text());
        for _ in 0..steps {
            s.step();
        }
        let mut c = Canvas::new(PREVIEW.0, PREVIEW.1);
        s.draw(&mut c);
        (s, c)
    }

    use crate::pins::fnv;

    fn lit(c: &Canvas) -> usize {
        c.pixels.iter().filter(|&&p| p & 0xFF_FFFF != 0).count()
    }

    #[test]
    fn names_read_back_and_unknown_ones_are_refused() {
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.name()), Some(k));
        }
        assert_eq!(Kind::parse(" Starfield "), Some(Kind::Starfield));
        assert_eq!(Kind::parse("flying toasters"), None);
    }

    #[test]
    fn options_are_held_to_their_ranges() {
        let o = Options {
            speed: 0,
            stars: 5000,
            shapes: 9,
            cycle_colors: false,
            photo_seconds: 1,
        }
        .clamped();
        assert_eq!(
            (o.speed, o.stars, o.shapes, o.photo_seconds),
            (1, 1000, 4, 3)
        );
    }

    #[test]
    fn blank_is_black() {
        let (_, c) = run(Kind::Blank, &Options::default(), 10);
        assert_eq!(lit(&c), 0);
        assert_eq!(c.get(0, 0), 0xFF00_0000);
    }

    #[test]
    fn advance_runs_whole_steps_and_keeps_the_rest() {
        let opts = Options::default();
        let mut a = Saver::new(Kind::Starfield, &opts, 152, 112, 3, &text());
        let mut b = a.clone();
        a.advance(STEP_MS * 2 + 10);
        a.advance(STEP_MS - 10);
        for _ in 0..3 {
            b.step();
        }
        let (mut ca, mut cb) = (Canvas::new(152, 112), Canvas::new(152, 112));
        a.draw(&mut ca);
        b.draw(&mut cb);
        assert_eq!(ca.pixels, cb.pixels, "three steps either way");
    }

    #[test]
    fn the_starfield_preview_frame() {
        let (_, c) = run(Kind::Starfield, &Options::default(), 20);
        crate::pins::check("saver/starfield", &[("frame 20".into(), fnv(&c))]);
        assert_eq!(lit(&c), 213, "lit pixels");
        let (_, again) = run(Kind::Starfield, &Options::default(), 20);
        assert_eq!(again.pixels, c.pixels, "the same seed draws the same frame");
    }

    #[test]
    fn stars_fly_out_from_the_middle() {
        let opts = Options::default();
        let mut s = Saver::new(Kind::Starfield, &opts, 152, 112, 7, &text());
        let Scene::Stars(before) = s.scene.clone() else {
            unreachable!()
        };
        s.step();
        let Scene::Stars(after) = &s.scene else {
            unreachable!()
        };
        let off = |st: &Star| {
            let (x, y) = project(st, 152.0, 112.0);
            ((x - 76.0).powi(2) + (y - 56.0).powi(2)).sqrt()
        };
        for (a, b) in before.iter().zip(after) {
            if b.z < a.z {
                assert!(off(b) >= off(a), "a star coming nearer moves out");
            } else {
                assert_eq!(b.z, 1.0, "a star that left starts again far off");
            }
        }
        let respawned = after.iter().filter(|b| b.z == 1.0).count();
        assert!(respawned < 30, "{respawned} stars left in one step");
    }

    #[test]
    fn the_mystify_preview_frame() {
        let (_, c) = run(Kind::Mystify, &Options::default(), 40);
        crate::pins::check("saver/mystify", &[("frame 40".into(), fnv(&c))]);
        assert_eq!(lit(&c), 1686, "lit pixels");
    }

    #[test]
    fn mystify_shapes_stay_on_screen_and_trail_outlines() {
        let opts = Options {
            speed: 10,
            ..Options::default()
        };
        let (s, _) = run(Kind::Mystify, &opts, 500);
        let Scene::Shapes(shapes) = &s.scene else {
            unreachable!()
        };
        assert_eq!(shapes.len(), 2);
        for sh in shapes {
            assert_eq!(sh.history.len(), TRAIL * TRAIL_GAP);
            for (x, y) in sh.at {
                assert!((0.0..152.0).contains(&x) && (0.0..112.0).contains(&y));
            }
        }
    }

    fn marks_at(kind: Kind, w: u32, h: u32, steps: usize) -> Vec<Mark> {
        let mut s = Saver::new(kind, &Options::default(), w, h, 7, &text());
        for _ in 0..steps {
            s.step();
        }
        s.marks()
    }

    #[test]
    fn starfield_marks_are_squares_on_each_star() {
        let mut s = Saver::new(Kind::Starfield, &Options::default(), 1920, 1080, 7, &text());
        for _ in 0..20 {
            s.step();
        }
        let marks = s.marks();
        let Scene::Stars(stars) = &s.scene else {
            unreachable!()
        };
        assert_eq!(marks.len(), 200, "one per star");
        for (m, st) in marks.iter().zip(stars) {
            assert_eq!(m.from, m.to, "a star has no length");
            assert_eq!(m.from, project(st, 1920.0, 1080.0));
            let level = m.color.r;
            assert_eq!((m.color.g, m.color.b), (level, level), "grey");
            assert!(level >= 60);
            let want = if st.z < 0.3 { 4.0 } else { 2.0 };
            assert_eq!(m.width, want, "2 wide at 1080 high, 4 when near");
        }
        assert!(marks.iter().any(|m| m.width == 4.0) && marks.iter().any(|m| m.width == 2.0));
    }

    #[test]
    fn mystify_marks_close_each_outline_of_the_trail() {
        let marks = marks_at(Kind::Mystify, 1920, 1080, 40);
        assert_eq!(
            marks.len(),
            2 * TRAIL * 4,
            "two shapes, five outlines, four edges"
        );
        for quad in marks.chunks(4) {
            for i in 0..4 {
                assert_eq!(quad[i].to, quad[(i + 1) % 4].from, "edges meet");
                assert_eq!(quad[i].color, quad[0].color, "one colour per outline");
                assert_eq!(quad[i].width, 2.0);
            }
        }
        assert_ne!(
            marks[0].color,
            marks[TRAIL * 4].color,
            "each shape its own hue"
        );
        for m in &marks {
            for (x, y) in [m.from, m.to] {
                assert!((0.0..1920.0).contains(&x) && (0.0..1080.0).contains(&y));
            }
        }
    }

    #[test]
    fn marks_scale_with_the_screen_and_lines_stay_one_unit_on_small_ones() {
        for kind in [Kind::Starfield, Kind::Mystify] {
            let half = marks_at(kind, 960, 540, 40);
            let full = marks_at(kind, 1920, 1080, 40);
            assert_eq!(half.len(), full.len());
            for (a, b) in half.iter().zip(&full) {
                for (p, q) in [(a.from, b.from), (a.to, b.to)] {
                    let d = ((p.0 * 2.0 - q.0).abs()).max((p.1 * 2.0 - q.1).abs());
                    assert!(d <= 2.0, "{kind:?}: {p:?} doubled is {q:?}");
                }
            }
        }
        assert!(
            marks_at(Kind::Mystify, 152, 112, 1)
                .iter()
                .all(|m| m.width == 1.0)
        );
        for kind in [Kind::Blank, Kind::Logo, Kind::Photos] {
            assert!(marks_at(kind, 152, 112, 1).is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn the_logo_preview_frame_and_its_bounce() {
        let (s, c) = run(Kind::Logo, &Options::default(), 30);
        crate::pins::check("saver/logo", &[("frame 30".into(), fnv(&c))]);
        let (word, (x, y)) = (s.logo().unwrap(), s.logo_at().unwrap());
        assert!(x >= 0 && y >= 0);
        assert!(x + word.width as i32 <= 152 && y + word.height as i32 <= 112);
        let mut s = Saver::new(Kind::Logo, &Options::default(), 152, 112, 7, &text());
        let first = s.logo_color();
        for _ in 0..400 {
            s.step();
        }
        assert_ne!(
            s.logo_color(),
            first,
            "a bounce in 400 steps changes the colour"
        );
        let still = Options {
            cycle_colors: false,
            ..Options::default()
        };
        let mut s = Saver::new(Kind::Logo, &still, 152, 112, 7, &text());
        for _ in 0..400 {
            s.step();
        }
        assert_eq!(s.logo_color(), Some(0));
    }

    /// The last letter of a white-on-black word as (x, y, level) for every pixel of its columns.
    fn last_letter(word: &Canvas) -> Vec<(i32, i32, u32)> {
        let (w, h) = (word.width as i32, word.height as i32);
        let ink = |x: i32| (0..h).any(|y| word.get(x, y) & 0xFF != 0);
        let right = (0..w).rev().find(|&x| ink(x)).unwrap();
        let left = (0..right).rev().find(|&x| !ink(x)).unwrap() + 1;
        (left & !1..(right + 2).min(w) & !1)
            .flat_map(|x| (0..h & !1).map(move |y| (x, y, word.get(x, y) & 0xFF)))
            .collect()
    }

    /// Whether every aligned 2x2 block of `px` is one level, as a scale-1 drawing doubled is.
    fn doubled(word: &Canvas, px: &[(i32, i32, u32)]) -> bool {
        px.iter()
            .filter(|&&(x, y, _)| x % 2 == 0 && y % 2 == 0)
            .all(|&(x, y, v)| {
                [(x + 1, y), (x, y + 1), (x + 1, y + 1)]
                    .iter()
                    .all(|&(x, y)| word.get(x, y) & 0xFF == v)
            })
    }

    #[test]
    fn the_logo_word_is_drawn_afresh_at_scale_2_and_moves_in_units() {
        let one = Saver::new(Kind::Logo, &Options::default(), 480, 270, 7, &text());
        let two = one.clone().at_scale(&text(), 2);
        let (w1, w2) = (one.logo().unwrap(), two.logo().unwrap());
        assert_eq!((w2.width, w2.height), (w1.width * 2, w1.height * 2));
        let words = [("@1".into(), fnv(&w1)), ("@2".into(), fnv(&w2))];
        crate::pins::check("saver/logo_word", &words);
        assert!(
            !doubled(&w2, &last_letter(&w2)),
            "monochrome, still redrawn"
        );
        let (mut one, mut two) = (one, two);
        for _ in 0..400 {
            one.step();
            two.step();
        }
        assert_eq!(two.logo_at(), one.logo_at(), "the word bounces in units");
        assert_eq!(two.logo_color(), one.logo_color());
    }

    #[test]
    fn a_smoothed_logo_word_has_soft_curves_at_scale_2() {
        let smooth = TextRenderer::load(&FontConfig {
            antialias: true,
            ..FontConfig::default()
        });
        let s =
            Saver::new(Kind::Logo, &Options::default(), 480, 270, 7, &smooth).at_scale(&smooth, 2);
        let word = s.logo().unwrap();
        let px = last_letter(&word);
        assert!(
            px.iter().any(|&(_, _, v)| (1..255).contains(&v)),
            "the last letter's curves are partly covered"
        );
        assert!(!doubled(&word, &px), "scale 2 is drawn, not doubled");
    }

    #[test]
    fn the_logo_word_is_white_tinted_to_its_colour() {
        let mut white = Canvas::new(2, 1);
        white.pixels = vec![0xFFFF_FFFF, 0xFF80_8080];
        let t = tint(&white, Color::rgb(0x40, 0xC0, 0xFF));
        assert_eq!(t.pixels, vec![0xFF40_C0FF, 0xFF20_6080]);
    }

    #[test]
    fn photos_without_pictures_say_so_in_a_grey_line_in_the_middle() {
        crate::pins::fonts();
        let text = text();
        let mut s = Saver::new(Kind::Photos, &Options::default(), 480, 270, 1, &text);
        assert!(s.note().is_none());
        s.no_photos(&text, Some("/srv/empty"));
        let note = s.note().expect("the line");
        let (x, y) = s.note_at().unwrap();
        assert_eq!(x, (480 - note.width as i32) / 2);
        assert_eq!(y, (270 - note.height as i32) / 2);
        let mut c = Canvas::new(480, 270);
        s.draw(&mut c);
        let lit = |r: Rect| {
            (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| c.get(x, y) & 0xFF_FFFF != 0))
        };
        assert!(
            lit(Rect::new(x, y, note.width as i32, note.height as i32)),
            "ink in the middle"
        );
        assert!(!lit(Rect::new(0, 0, 480, y)), "black above it");
        assert!(note.width < 480, "it fits the screen");
        let mut sharp =
            Saver::new(Kind::Photos, &Options::default(), 480, 270, 1, &text).at_scale(&text, 2);
        sharp.no_photos(&text, None);
        let n = sharp.note().unwrap();
        assert_eq!(
            sharp.note_at().unwrap().0,
            (480 - n.width as i32 / 2) / 2,
            "units at scale 2"
        );
        let notes = [
            ("@1 folder".into(), fnv(note)),
            ("@2 no folder".into(), fnv(n)),
        ];
        crate::pins::check("saver/no_photos", &notes);
        s.push_photo(Canvas::new(480, 270));
        assert!(s.note().is_none(), "a picture takes the line away");
    }

    #[test]
    fn photos_ask_once_fade_in_then_hold() {
        let opts = Options {
            photo_seconds: 3,
            ..Options::default()
        };
        let mut s = Saver::new(Kind::Photos, &opts, 4, 2, 1, &text());
        assert!(
            s.take_photo_request(),
            "the first picture is asked for at once"
        );
        assert!(!s.take_photo_request(), "and only once");
        assert_eq!(s.photo_wait_ms(), None, "nothing changes until it comes");
        let mut red = Canvas::new(4, 2);
        red.fill_rect(red.bounds(), Color::rgb(255, 0, 0));
        s.push_photo(red);
        for _ in 0..15 {
            s.step();
        }
        let mut c = Canvas::new(4, 2);
        s.draw(&mut c);
        assert_eq!(c.get(0, 0), 0xFF7E_0000, "red at 495 of 1000 ms over black");
        for _ in 0..16 {
            s.step();
        }
        assert_eq!(s.photo_fade(), None, "the fade has ended");
        assert_eq!(s.photo_wait_ms(), Some(3000));
        assert!(!s.take_photo_request());
        for _ in 0..91 {
            s.step();
        }
        assert!(s.take_photo_request(), "the next is asked for after 3 s");
    }

    #[test]
    fn a_photo_its_host_shows_keeps_no_pixels_and_the_timing_of_one_drawn_here() {
        let new = || Saver::new(Kind::Photos, &Options::default(), 4, 2, 1, &text());
        let (mut drawn, mut hosted) = (new(), new());
        for _ in 0..2 {
            for s in [&mut drawn, &mut hosted] {
                assert!(s.take_photo_request());
            }
            drawn.push_photo(Canvas::new(4, 2));
            hosted.photo_shown_by_host();
            for _ in 0..2 {
                assert_eq!(hosted.photo_fade(), drawn.photo_fade());
                assert_eq!(hosted.photo_wait_ms(), drawn.photo_wait_ms());
                let Scene::Photos(p) = &hosted.scene else {
                    panic!("a Photos saver");
                };
                let kept = [&p.shown, &p.incoming].into_iter().flatten();
                assert_eq!(kept.map(|c| c.pixels.len()).sum::<usize>(), 0);
                for s in [&mut drawn, &mut hosted] {
                    s.advance(PHOTO_FADE_MS + STEP_MS);
                }
            }
            let hold = Options::default().photo_seconds as u64 * 1000;
            for s in [&mut drawn, &mut hosted] {
                s.advance(hold);
            }
        }
    }

    #[test]
    fn a_photo_held_in_one_wait_asks_for_the_next_when_it_ends() {
        let opts = Options {
            photo_seconds: 3,
            ..Options::default()
        };
        let mut s = Saver::new(Kind::Photos, &opts, 4, 2, 1, &text());
        assert!(s.take_photo_request());
        s.push_photo(Canvas::new(4, 2));
        s.advance(PHOTO_FADE_MS + STEP_MS);
        assert_eq!(s.photo_fade(), None, "the fade has ended");
        let wait = s.photo_wait_ms().unwrap();
        assert_eq!(wait, 3000);
        s.advance(wait);
        assert!(
            s.take_photo_request(),
            "the next is asked for after one 3 s wait"
        );
    }

    #[test]
    fn a_round_without_a_picture_asks_again_one_hold_later() {
        let opts = Options {
            photo_seconds: 3,
            ..Options::default()
        };
        let mut s = Saver::new(Kind::Photos, &opts, 4, 2, 1, &text());
        assert!(s.take_photo_request());
        s.photo_missed();
        assert!(!s.take_photo_request(), "nothing up: still a hold first");
        assert_eq!(s.photo_wait_ms(), Some(3000));
        s.advance(3000);
        assert!(s.take_photo_request(), "asked again after the hold");

        s.push_photo(Canvas::new(4, 2));
        s.advance(PHOTO_FADE_MS + STEP_MS);
        s.advance(3000);
        assert!(s.take_photo_request());
        s.photo_missed();
        assert!(!s.take_photo_request(), "the photo up holds again");
        assert_eq!(s.photo_wait_ms(), Some(3000));
        s.advance(3000);
        assert!(s.take_photo_request());
    }

    #[test]
    fn a_rounds_own_time_does_not_count_toward_the_next_hold() {
        let opts = Options {
            photo_seconds: 3,
            ..Options::default()
        };
        let mut s = Saver::new(Kind::Photos, &opts, 4, 2, 1, &text());
        for shown in [false, true] {
            if shown {
                s.push_photo(Canvas::new(4, 2));
                s.advance(PHOTO_FADE_MS + STEP_MS);
                s.advance(3000);
            }
            assert!(s.take_photo_request(), "shown {shown}");
            assert_eq!(
                s.photo_wait_ms(),
                None,
                "shown {shown}: no wait while asked"
            );
            s.advance(10_000);
            s.photo_missed();
            s.advance(0);
            assert!(
                !s.take_photo_request(),
                "shown {shown}: one hold after the miss"
            );
            assert_eq!(s.photo_wait_ms(), Some(3000), "shown {shown}");
            s.advance(3000);
        }
    }

    #[test]
    fn a_photo_is_fitted_whole_and_centred() {
        let mut wide = Canvas::new(8, 2);
        wide.fill_rect(wide.bounds(), Color::rgb(0, 0, 255));
        let f = fit(&wide, 4, 4);
        assert_eq!((f.width, f.height), (4, 4));
        assert_eq!(f.get(0, 0), 0xFF00_0000, "black above");
        assert_eq!(f.get(0, 1), 0xFF00_00FF, "4x1 on row 1");
        assert_eq!(f.get(3, 1), 0xFF00_00FF);
        assert_eq!(f.get(0, 2), 0xFF00_0000, "black below");
    }
}
