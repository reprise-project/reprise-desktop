//! Glass notification parts: the sheet, the icon's well, the pills, the close
//! button and the "+N more" chip, each lit glass drawn at the output scale.

use super::paint::dominant_colour;
use super::tint::{self, Surface};
use super::{NotifyStyle, Settings};
use crate::backdrop::corner_radius;
use crate::raster::{Canvas, Insets, Rect};
use crate::shape::{
    CLEAR, Px, Stops, centre, draw, ellipse, mix, over, pack, phi, premul, rounded,
    rounded_distance, scale, shares, smooth, stroke, unpack,
};
use crate::style::{NotifyInks, NotifyLook, SQUIRCLE_ROUND, SheetShape, SheetSpec, State, Well};
use crate::theme::Color;

pub static LOZENGE_CORNER: [i32; 25] = crate::backdrop::round_corner();
pub static HALO_CORNER: [i32; 29] = crate::backdrop::round_corner();
/// The Halo's breakout well, whose top half stands above the sheet.
pub static WELL_CORNER: [i32; 14] = crate::backdrop::round_corner();
pub static DROPLET_CORNER: [i32; 33] = crate::backdrop::round_corner();

/// The sheet's shadows fade out inside it.
const LOZENGE_MARGIN: Insets = Insets {
    left: 28,
    top: 20,
    right: 28,
    bottom: 40,
};

/// The well's glow reaches `GLOW_REACH` above it, inside the top margin.
const HALO_MARGIN: Insets = Insets {
    top: 36,
    ..LOZENGE_MARGIN
};

/// The tint toned by `tone` ([`toned`]), at `top`, `mid` (at `WASH_MID` down) and `foot`. Dark
/// deepens it so the light inks keep their contrast over a bright backdrop.
struct Wash {
    tone: f64,
    top: u8,
    mid: u8,
    foot: u8,
}

const LIGHT_WASH: Wash = Wash {
    tone: 0.35,
    top: 195,
    mid: 115,
    foot: 60,
};
const DARK_WASH: Wash = Wash {
    tone: -0.6,
    top: 200,
    mid: 80,
    foot: 30,
};
const WASH_MID: f64 = 0.55;

const HALO_GLOW: u8 = 191;
/// Lifted so the glow shows over a backdrop of the icon's own hue.
const GLOW_LIFT: f64 = 0.25;
/// An icon without a colour glows white and leaves the glass unwashed.
const PLAIN_GLOW: u8 = 90;
const GLOW_REACH: f64 = 28.0;
/// Light and dark; the ring's outer `RING_SOFT` fades out.
const HALO_RING: (u8, u8) = (70, 50);
const RING_W: f64 = 4.0;
const RING_SOFT: f64 = 1.5;

const WHITE: Color = Color::rgb(0xFF, 0xFF, 0xFF);
const BLACK: Color = Color::rgb(0, 0, 0);

type Ink = (Color, u8);

/// A shadow cast by a body: moved `drop` down, shrunk by `spread`, blurred by `sigma`, design px.
struct Cast {
    drop: f64,
    spread: f64,
    sigma: f64,
}

/// A deep drop that lifts the sheet, under a close, tighter one.
const KEY_SHADOW: Cast = Cast {
    drop: 10.0,
    spread: 8.0,
    sigma: 12.0,
};
const AMBIENT_SHADOW: Cast = Cast {
    drop: 3.0,
    spread: 0.0,
    sigma: 5.0,
};

/// The pool is whole out to `POOL_CORE` of its reach, then fades.
const POOL_CORE: f64 = 0.35;

/// One mode's sheet glass. `veil` lies over the glass colour's plain glass with at least its
/// alpha, more where the ink needs it ([`veiled`]). `pool` is the light pooled at (0.2 w, 0),
/// reaching 0.8 w across and 1.5 h down. `shadow` is the key and ambient alphas.
struct SheetGlass {
    veil: Ink,
    rim: Ink,
    hover_rim: Ink,
    top: Ink,
    foot: Ink,
    pool: Ink,
    shadow: (u8, u8),
}

const LIGHT_SHEET: SheetGlass = SheetGlass {
    veil: (WHITE, 40),
    rim: (WHITE, 89),
    hover_rim: (WHITE, 140),
    top: (WHITE, 204),
    foot: (WHITE, 51),
    pool: (WHITE, 150),
    shadow: (96, 48),
};

const DARK_SHEET: SheetGlass = SheetGlass {
    veil: (Color::rgb(0x1E, 0x1E, 0x1E), 100),
    rim: (WHITE, 46),
    hover_rim: (WHITE, 77),
    top: (WHITE, 77),
    foot: (WHITE, 26),
    pool: (WHITE, 64),
    shadow: (170, 90),
};

const LIGHT_INKS: NotifyInks = NotifyInks {
    title: Color::rgb(0x0F, 0x16, 0x26),
    text: Color::rgb(0x2B, 0x34, 0x45),
    app: Color::rgb(0x5B, 0x65, 0x77),
};

const DARK_INKS: NotifyInks = NotifyInks {
    title: Color::rgb(0xFF, 0xFF, 0xFF),
    text: Color::rgb(0xE3, 0xE7, 0xEE),
    app: Color::rgb(0xA8, 0xB0, 0xBD),
};

impl NotifyStyle {
    pub const fn shape(self) -> SheetShape {
        match self {
            NotifyStyle::Lozenge => SheetShape::Lozenge,
            NotifyStyle::Halo => SheetShape::Halo,
            NotifyStyle::Droplet => SheetShape::Droplet,
        }
    }
}

/// `s`'s sheets: the focused frame's plain glass in the glass colour ([`tint::plain`]) under the
/// mode's veil. Glass a frame inks white, dark mode's or Smoked's, takes the dark sheet and its
/// light inks.
pub fn look(s: &Settings) -> NotifyLook {
    let dark = !super::light_glass(s.material, s.mode);
    let (glass, inks) = match dark {
        true => (&DARK_SHEET, DARK_INKS),
        false => (&LIGHT_SHEET, LIGHT_INKS),
    };
    NotifyLook {
        inks,
        dark,
        fill: veiled(tint::plain(s, Surface::Active), glass.veil, &inks),
        corner,
        margin,
        sheet,
        bead,
        well,
        pill,
        close,
        chip,
        colour: dominant_colour,
    }
}

/// The backdrop a sheet's inks are read against.
const READ_OVER: Color = Color::rgb(0x80, 0x80, 0x80);
/// The least contrast of the title and body text, and of the app line, over [`READ_OVER`].
const TEXT_CONTRAST: f64 = 4.5;
const APP_CONTRAST: f64 = 3.0;

/// `veil` over `glass` at the veil's alpha or the least alpha above it at which `inks` read over
/// the sheet laid on [`READ_OVER`].
fn veiled(glass: Px, (veil, least): Ink, inks: &NotifyInks) -> Px {
    let at = |a: f64| {
        over(
            (
                a,
                [veil.r, veil.g, veil.b].map(|v| f64::from(v) * a / 255.0),
            ),
            glass,
        )
    };
    let reads = |a: f64| {
        let c = seen(at(a));
        c.contrast(inks.title) >= TEXT_CONTRAST
            && c.contrast(inks.text) >= TEXT_CONTRAST
            && c.contrast(inks.app) >= APP_CONTRAST
    };
    let (mut lo, mut hi) = (f64::from(least), 255.0);
    if reads(lo) {
        return at(lo);
    }
    for _ in 0..16 {
        let mid = (lo + hi) / 2.0;
        if reads(mid) { hi = mid } else { lo = mid }
    }
    at(hi)
}

/// The sheet's glass `p` laid on [`READ_OVER`].
fn seen(p: Px) -> Color {
    let v = pack(over(p, premul(READ_OVER, 255)));
    Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn corner(shape: SheetShape) -> &'static [i32] {
    match shape {
        SheetShape::Lozenge => &LOZENGE_CORNER,
        SheetShape::Halo => &HALO_CORNER,
        SheetShape::Droplet => &DROPLET_CORNER,
    }
}

fn margin(shape: SheetShape) -> Insets {
    match shape {
        SheetShape::Lozenge | SheetShape::Droplet => LOZENGE_MARGIN,
        SheetShape::Halo => HALO_MARGIN,
    }
}

fn sheet_glass(l: &NotifyLook) -> &'static SheetGlass {
    if l.dark { &DARK_SHEET } else { &LIGHT_SHEET }
}

fn px((c, a): Ink) -> Px {
    premul(c, a)
}

struct Lit {
    fill: Px,
    rim: Px,
    rim_w: f64,
    top: Px,
    foot: Px,
}

/// A body's lit glass and coverage; `cov(inset, dy)` is its coverage shrunk by `inset`
/// and moved down `dy` device px. The top and foot crescents are where a 1 design px shift uncovers.
fn lit(cov: impl Fn(f64, f64) -> f64, k: f64, l: &Lit) -> (Px, f64) {
    let c = cov(0.0, 0.0);
    if c <= 0.0 {
        return (CLEAR, 0.0);
    }
    let ring = (c - cov(l.rim_w, 0.0)).max(0.0);
    let top = (c - cov(0.0, k)).max(0.0);
    let foot = (c - cov(0.0, -k)).max(0.0);
    let mut p = scale(l.fill, c);
    p = over(scale(l.rim, ring), p);
    p = over(scale(l.foot, foot), p);
    p = over(scale(l.top, top), p);
    (p, c)
}

/// The share (0..1) of the rounded rect `(x0, y0, w, h, r)` blurred by `sigma` along row `py`,
/// design px, worked out once per row: exact across it, integrated down 16 rows.
struct Blur {
    sigma: f64,
    norm: f64,
    step: f64,
    /// Each row's span `(a, b)` across and its weight down; none when the rect is out of reach.
    samples: [(f64, f64, f64); Blur::N],
    n: usize,
}

impl Blur {
    const N: usize = 16;

    fn row(py: f64, (x0, y0, w, h, r): (f64, f64, f64, f64, f64), sigma: f64) -> Blur {
        let mut blur = Blur {
            sigma,
            norm: 1.0 / (sigma * (2.0 * std::f64::consts::PI).sqrt()),
            step: 0.0,
            samples: [(0.0, 0.0, 0.0); Blur::N],
            n: 0,
        };
        let (lo, hi) = ((py - 3.0 * sigma).max(y0), (py + 3.0 * sigma).min(y0 + h));
        if lo >= hi {
            return blur;
        }
        blur.step = (hi - lo) / Blur::N as f64;
        for (i, sample) in blur.samples.iter_mut().enumerate() {
            let y = lo + (i as f64 + 0.5) * blur.step;
            let dy = (y0 + r - y).max(y - (y0 + h - r)).max(0.0);
            let inset = r - (r * r - dy * dy).max(0.0).sqrt();
            let t = (py - y) / sigma;
            *sample = (x0 + inset, x0 + w - inset, (-0.5 * t * t).exp());
        }
        blur.n = Blur::N;
        blur
    }

    /// The share at `px` on the row.
    fn at(&self, px: f64) -> f64 {
        let mut last: Option<(f64, f64, f64)> = None;
        self.samples[..self.n]
            .iter()
            .map(|&(a, b, down)| {
                let across = match last {
                    Some((la, lb, v)) if (la, lb) == (a, b) => v,
                    _ => {
                        let v = phi((px - a) / self.sigma) - phi((px - b) / self.sigma);
                        last = Some((a, b, v));
                        v
                    }
                };
                across * self.norm * down * self.step
            })
            .sum::<f64>()
            .clamp(0.0, 1.0)
    }
}

/// How `how` casts `body` = (x, y, w, h, r) along the row `uy`, design px.
fn cast_row(how: &Cast, uy: f64, (x, y, w, h, r): (f64, f64, f64, f64, f64)) -> Blur {
    let s = how.spread;
    let shape = (
        x + s,
        y + how.drop + s,
        w - 2.0 * s,
        h - 2.0 * s,
        (r - s).max(0.0),
    );
    Blur::row(uy, shape, how.sigma)
}

/// `p` over `c` of its pixel with `shade` on the share it leaves uncovered.
fn cast_under(p: Px, c: f64, shade: Px) -> Px {
    let u = scale(shade, 1.0 - c);
    (p.0 + u.0, std::array::from_fn(|i| p.1[i] + u.1[i]))
}

fn footprint(spec: &SheetSpec) -> Rect {
    let body = Rect::new(0, 0, spec.size.0, spec.size.1);
    spec.breakout.map_or(body, |b| body.union(&b))
}

/// `well` is `(x, y, w, h, r)`, design px from the canvas.
struct Halo {
    well: (f64, f64, f64, f64, f64),
    wash: [(f64, Px); 3],
    /// The sheet's top glass, pool and wash, filling the whole well.
    glass: Px,
    glow: Px,
    ring: Px,
}

/// `c` moved `k` of the way to white, or for a negative `k` to black.
fn toned(c: Color, k: f64) -> Color {
    let to = if k < 0.0 { 0.0 } else { 255.0 };
    let t = |v: u8| (f64::from(v) + (to - f64::from(v)) * k.abs()).round() as u8;
    Color::rgb(t(c.r), t(c.g), t(c.b))
}

impl Halo {
    fn of(l: &NotifyLook, spec: &SheetSpec, (sx, sy): (f64, f64)) -> Option<Halo> {
        let b = spec.breakout?;
        match spec.shape {
            SheetShape::Lozenge | SheetShape::Droplet => return None,
            SheetShape::Halo => {}
        }
        let side = f64::from(b.width);
        let well = (
            sx + f64::from(b.x),
            sy + f64::from(b.y),
            side,
            f64::from(b.height),
            SQUIRCLE_ROUND * side,
        );
        let (w, ring) = if l.dark {
            (&DARK_WASH, HALO_RING.1)
        } else {
            (&LIGHT_WASH, HALO_RING.0)
        };
        let ring = premul(WHITE, ring);
        let (fill, pool) = (l.fill, px(sheet_glass(l).pool));
        Some(match spec.tint {
            Some(t) => {
                let c = toned(t, w.tone);
                Halo {
                    well,
                    wash: [
                        (0.0, premul(c, w.top)),
                        (WASH_MID, premul(c, w.mid)),
                        (1.0, premul(c, w.foot)),
                    ],
                    glass: over(pool, over(premul(c, w.top), fill)),
                    glow: premul(toned(t, GLOW_LIFT), HALO_GLOW),
                    ring,
                }
            }
            None => Halo {
                well,
                wash: [(0.0, CLEAR); 3],
                glass: over(pool, fill),
                glow: premul(WHITE, PLAIN_GLOW),
                ring,
            },
        })
    }

    fn wash(&self, t: f64) -> Px {
        Stops(&self.wash).at(t)
    }

    /// `sheet` at the device pixel (`x`, `y`), middle (`ux`, `uy`), lit by the glow and ring. The
    /// well is one glass above and over the sheet: its top wash, no glow.
    fn light(&self, sheet: Px, x: f64, y: f64, (ux, uy): (f64, f64), k: f64) -> Px {
        let (wx, wy, w, h, r) = self.well;
        let out = rounded_distance(ux - wx, uy - wy, w, h, r).max(0.0);
        let outside = 1.0 - rounded(x - wx * k, y - wy * k, w * k, h * k, r * k);
        let glow = scale(self.glow, outside * (1.0 - smooth(out / GLOW_REACH)));
        let ring = outside * (1.0 - smooth((out - RING_W + RING_SOFT) / RING_SOFT));
        let behind = shares(&[(sheet, outside), (self.glass, 1.0 - outside)]);
        over(scale(self.ring, ring), over(glow, behind))
    }
}

fn sheet(l: &NotifyLook, spec: &SheetSpec, d: i32) -> Canvas {
    let r = f64::from(corner_radius(corner(spec.shape)));
    glass_body(l, spec, margin(spec.shape), r, d)
}

/// The bead's shadow room on every side, so the bead centres in its canvas.
const BEAD_MARGIN: Insets = Insets {
    left: 20,
    top: 20,
    right: 20,
    bottom: 20,
};

/// A round drop `size` across in the sheet's glass: its rim, crescents, pool and shadow.
fn bead(l: &NotifyLook, size: i32, d: i32) -> Canvas {
    let spec = SheetSpec {
        shape: SheetShape::Droplet,
        size: (size, size),
        tint: None,
        hot_close: false,
        breakout: None,
    };
    glass_body(l, &spec, BEAD_MARGIN, f64::from(size) / 2.0, d)
}

/// `spec`'s glass with corners of radius `r` design px, grown by `m`.
fn glass_body(l: &NotifyLook, spec: &SheetSpec, m: Insets, r: f64, d: i32) -> Canvas {
    let d = d.max(1);
    let k = f64::from(d);
    let f = footprint(spec);
    let (ox, oy) = (m.left - f.x, m.top - f.y);
    let (cw, ch) = (f.width + m.left + m.right, f.height + m.top + m.bottom);
    let g = sheet_glass(l);
    let (w, h) = (f64::from(spec.size.0), f64::from(spec.size.1));
    let (sx, sy) = (f64::from(ox), f64::from(oy));
    let glass = Lit {
        fill: l.fill,
        rim: px(if spec.hot_close { g.hover_rim } else { g.rim }),
        rim_w: k,
        top: px(g.top),
        foot: px(g.foot),
    };
    let pool = px(g.pool);
    let body = (sx, sy, w, h, r);
    let halo = Halo::of(l, spec, (sx, sy));
    let shadows = std::cell::RefCell::new(None::<(f64, [Blur; 2])>);
    draw(cw, ch, d, |x, y| {
        let (ux, uy) = (centre(x as i32, d) + 0.5, centre(y as i32, d) + 0.5);
        let wash = halo.as_ref().map_or(CLEAR, |hl| hl.wash((uy - sy) / h));
        let cov = |inset: f64, dy: f64| {
            rounded(
                x - sx * k - inset,
                y - sy * k - dy - inset,
                w * k - 2.0 * inset,
                h * k - 2.0 * inset,
                (r * k - inset).max(0.0),
            )
        };
        let t = ((ux - sx - 0.2 * w) / (0.8 * w)).hypot((uy - sy) / (1.5 * h));
        let lift = 1.0 - smooth((t - POOL_CORE) / (1.0 - POOL_CORE));
        let fill = over(scale(pool, lift), over(wash, glass.fill));
        let (mut p, c) = lit(cov, k, &Lit { fill, ..glass });
        if c < 1.0 {
            let mut shadows = shadows.borrow_mut();
            if shadows.as_ref().is_none_or(|(row, _)| *row != uy) {
                let rows = [&KEY_SHADOW, &AMBIENT_SHADOW].map(|how| cast_row(how, uy, body));
                *shadows = Some((uy, rows));
            }
            let Some((_, [key, ambient])) = shadows.as_ref() else {
                unreachable!("set above");
            };
            let key = f64::from(g.shadow.0) * key.at(ux);
            let ambient = f64::from(g.shadow.1) * ambient.at(ux);
            let a = 255.0 - (255.0 - key) * (255.0 - ambient) / 255.0;
            p = cast_under(p, c, (a, [0.0; 3]));
        }
        match &halo {
            Some(h) => h.light(p, x, y, (ux, uy), k),
            None => p,
        }
    })
}

/// The well's shadow room on every side, design px.
const WELL_PAD: i32 = 4;

struct WellGlass {
    fill: Ink,
    /// The badge's disc, frosted enough to part its icon from the picture.
    badge: Ink,
    rim: Ink,
    top: Ink,
    ring: Ink,
    shadow: u8,
}

const LIGHT_WELL: WellGlass = WellGlass {
    fill: (WHITE, 64),
    badge: (WHITE, 165),
    rim: (WHITE, 110),
    top: (WHITE, 190),
    ring: (WHITE, 215),
    shadow: 46,
};

const DARK_WELL: WellGlass = WellGlass {
    fill: (WHITE, 26),
    badge: (Color::rgb(0x3A, 0x40, 0x4A), 200),
    rim: (WHITE, 41),
    top: (WHITE, 77),
    ring: (WHITE, 120),
    shadow: 90,
};

const WELL_SHADOW: Cast = Cast {
    drop: 1.0,
    spread: 0.0,
    sigma: 1.2,
};
const BADGE_RING: f64 = 1.5;

fn well(l: &NotifyLook, kind: Well, size: i32, d: i32) -> Canvas {
    let d = d.max(1);
    let k = f64::from(d);
    let g = if l.dark { &DARK_WELL } else { &LIGHT_WELL };
    let (p, s) = (f64::from(WELL_PAD), f64::from(size));
    let r = match kind {
        Well::Squircle => SQUIRCLE_ROUND * s,
        Well::Round | Well::Badge => s / 2.0,
    };
    let (fill, rim, rim_w) = match kind {
        Well::Badge => (g.badge, g.ring, BADGE_RING * k),
        Well::Squircle | Well::Round => (g.fill, g.rim, k),
    };
    let glass = Lit {
        fill: px(fill),
        rim: px(rim),
        rim_w,
        top: px(g.top),
        foot: CLEAR,
    };
    let shade = premul(BLACK, g.shadow);
    let side = size + 2 * WELL_PAD;
    draw(side, side, d, |x, y| {
        let cov = |inset: f64, dy: f64| match kind {
            Well::Squircle => rounded(
                x - p * k - inset,
                y - p * k - dy - inset,
                s * k - 2.0 * inset,
                s * k - 2.0 * inset,
                (r * k - inset).max(0.0),
            ),
            Well::Round | Well::Badge => {
                let (c, rr) = ((p + s / 2.0) * k, r * k - inset);
                ellipse(x, y - dy, c, c, rr, rr)
            }
        };
        let (q, c) = lit(cov, k, &glass);
        if c >= 1.0 {
            return q;
        }
        let (ux, uy) = (centre(x as i32, d) + 0.5, centre(y as i32, d) + 0.5);
        let share = cast_row(&WELL_SHADOW, uy, (p, p, s, s, r)).at(ux);
        cast_under(q, c, scale(shade, share))
    })
}

/// A pill's face: its fill from top to foot, rim and lit top edge.
struct Face {
    fill: (Ink, Ink),
    rim: Ink,
    top: Ink,
}

const fn face(top: Ink, foot: Ink, rim: Ink, edge: Ink) -> Face {
    Face {
        fill: (top, foot),
        rim,
        top: edge,
    }
}

const DIM: Color = Color::rgb(0xDC, 0xE2, 0xEB);

/// Normal, Hot, Pressed and Disabled.
const LIGHT_PILL: [Face; 4] = [
    face((WHITE, 242), (WHITE, 153), (BLACK, 16), (WHITE, 255)),
    face((WHITE, 255), (WHITE, 214), (BLACK, 22), (WHITE, 255)),
    face((DIM, 235), (WHITE, 200), (BLACK, 30), (WHITE, 90)),
    face((WHITE, 130), (WHITE, 80), (BLACK, 10), (WHITE, 140)),
];

const DARK_PILL: [Face; 4] = [
    face((WHITE, 82), (WHITE, 31), (WHITE, 56), (WHITE, 153)),
    face((WHITE, 112), (WHITE, 54), (WHITE, 77), (WHITE, 190)),
    face((WHITE, 36), (WHITE, 26), (WHITE, 46), (WHITE, 56)),
    face((WHITE, 34), (WHITE, 14), (WHITE, 31), (WHITE, 61)),
];

fn state_index(state: State) -> usize {
    match state {
        State::Hot | State::BarHot | State::InactiveHot | State::CheckedHot => 1,
        State::Pressed => 2,
        State::Disabled => 3,
        _ => 0,
    }
}

/// A `w` x `h` lozenge (radius `h / 2`) in `face`'s glass.
fn lozenge(f: &Face, (w, h): (i32, i32), d: i32) -> Canvas {
    let d = d.max(1);
    let k = f64::from(d);
    let (fw, fh) = (f64::from(w), f64::from(h));
    let (top, foot) = (px(f.fill.0), px(f.fill.1));
    draw(w, h, d, |x, y| {
        let t = ((centre(y as i32, d) + 0.5) / fh).clamp(0.0, 1.0);
        let glass = Lit {
            fill: mix(top, foot, t),
            rim: px(f.rim),
            rim_w: k,
            top: px(f.top),
            foot: CLEAR,
        };
        let cov = |inset: f64, dy: f64| {
            rounded(
                x - inset,
                y - dy - inset,
                fw * k - 2.0 * inset,
                fh * k - 2.0 * inset,
                (fh * k / 2.0 - inset).max(0.0),
            )
        };
        lit(cov, k, &glass).0
    })
}

fn pill(l: &NotifyLook, size: (i32, i32), state: State, d: i32) -> Canvas {
    let faces = if l.dark { &DARK_PILL } else { &LIGHT_PILL };
    lozenge(&faces[state_index(state)], size, d)
}

const LIGHT_CHIP: [Face; 2] = [
    face((WHITE, 120), (WHITE, 97), (WHITE, 89), (WHITE, 204)),
    face((WHITE, 170), (WHITE, 130), (WHITE, 140), (WHITE, 230)),
];

const DARK_CHIP: [Face; 2] = [
    face(
        (Color::rgb(0x1C, 0x20, 0x26), 150),
        (Color::rgb(0x1C, 0x20, 0x26), 140),
        (WHITE, 46),
        (WHITE, 77),
    ),
    face(
        (Color::rgb(0x2A, 0x30, 0x39), 160),
        (Color::rgb(0x2A, 0x30, 0x39), 150),
        (WHITE, 77),
        (WHITE, 110),
    ),
];

fn chip(l: &NotifyLook, size: (i32, i32), state: State, d: i32) -> Canvas {
    let faces = if l.dark { &DARK_CHIP } else { &LIGHT_CHIP };
    lozenge(&faces[usize::from(state_index(state) == 1)], size, d)
}

/// The close button's side and its cross's reach from the middle, design px.
const CLOSE: i32 = 20;
const CROSS_ARM: f64 = 3.5;
const CROSS_WIDTH: f64 = 1.5;

/// Normal, Hot, Pressed and Disabled: the disc's face and the cross's ink.
const LIGHT_CLOSE: [(Face, Ink); 4] = [
    (
        face((WHITE, 150), (WHITE, 120), (BLACK, 18), (WHITE, 230)),
        (Color::rgb(0x3A, 0x42, 0x50), 255),
    ),
    (
        face((WHITE, 230), (WHITE, 200), (BLACK, 26), (WHITE, 255)),
        (Color::rgb(0x0F, 0x16, 0x26), 255),
    ),
    (
        face((DIM, 230), (DIM, 210), (BLACK, 32), (WHITE, 80)),
        (Color::rgb(0x0F, 0x16, 0x26), 255),
    ),
    (
        face((WHITE, 90), (WHITE, 70), (BLACK, 10), (WHITE, 120)),
        (Color::rgb(0x3A, 0x42, 0x50), 110),
    ),
];

const DARK_CLOSE: [(Face, Ink); 4] = [
    (
        face((WHITE, 60), (WHITE, 40), (WHITE, 90), (WHITE, 120)),
        (Color::rgb(0xE3, 0xE7, 0xEE), 255),
    ),
    (
        face((WHITE, 96), (WHITE, 70), (WHITE, 120), (WHITE, 170)),
        (WHITE, 255),
    ),
    (
        face((WHITE, 30), (WHITE, 26), (WHITE, 70), (WHITE, 40)),
        (Color::rgb(0xC8, 0xCD, 0xD6), 255),
    ),
    (
        face((WHITE, 30), (WHITE, 20), (WHITE, 40), (WHITE, 50)),
        (Color::rgb(0xE3, 0xE7, 0xEE), 110),
    ),
];

fn close(l: &NotifyLook, state: State, d: i32) -> Canvas {
    let d = d.max(1);
    let k = f64::from(d);
    let faces = if l.dark { &DARK_CLOSE } else { &LIGHT_CLOSE };
    let (f, ink) = &faces[state_index(state)];
    let mut c = lozenge(f, (CLOSE, CLOSE), d);
    let mid = f64::from(CLOSE) / 2.0 * k;
    let a = CROSS_ARM * k;
    let arms = [
        [(mid - a, mid - a), (mid + a, mid + a)],
        [(mid + a, mid - a), (mid - a, mid + a)],
    ];
    let ink = px(*ink);
    let cross = draw(CLOSE, CLOSE, d, |x, y| {
        let cov = arms
            .iter()
            .map(|pts| stroke(x, y, pts, CROSS_WIDTH * k))
            .fold(0.0, f64::max);
        scale(ink, cov)
    });
    for (p, q) in c.pixels.iter_mut().zip(&cross.pixels) {
        *p = pack(over(unpack(*q), unpack(*p)));
    }
    c
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::backdrop::corner_radius;
    use crate::glass::Mode;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::shape::{over, pack, premul, unpack};
    use crate::style::{SheetSpec, State, Well};
    use crate::theme::Color;

    use crate::pins::fnv;

    fn spec(w: i32, h: i32) -> SheetSpec {
        SheetSpec {
            shape: SheetShape::Lozenge,
            size: (w, h),
            tint: None,
            hot_close: false,
            breakout: None,
        }
    }

    fn mode(dark: bool) -> Mode {
        if dark { Mode::Dark } else { Mode::Light }
    }

    fn look(m: Mode) -> NotifyLook {
        super::look(&Settings {
            mode: m,
            ..Settings::default()
        })
    }

    const M: Insets = LOZENGE_MARGIN;

    #[test]
    fn sheet_pins_per_state_mode_and_scale() {
        let cases = [1, 2].into_iter().flat_map(|d| {
            [false, true]
                .into_iter()
                .flat_map(move |dark| [false, true].map(|hot| (dark, hot, d)))
        });
        let got: Vec<_> = cases
            .map(|(dark, hot, d)| {
                let l = look(mode(dark));
                let c = (l.sheet)(
                    &l,
                    &SheetSpec {
                        hot_close: hot,
                        ..spec(360, 96)
                    },
                    d,
                );
                (format!("dark={dark} hot_close={hot} {d}"), fnv(&c))
            })
            .collect();
        crate::pins::check("glass/notify_sheet", &got);
    }

    fn glass(color: Color, intensity: u8, m: Mode) -> Settings {
        Settings {
            color,
            intensity,
            mode: m,
            ..Settings::default()
        }
    }

    fn ruby(m: Mode) -> Settings {
        let ruby = super::super::tint::SWATCHES[7];
        assert_eq!(ruby.name, "ruby");
        glass(ruby.color, 100, m)
    }

    const SLATE: Color = Color::rgb(83, 83, 83);

    /// Every swatch at its own intensity and at 0 and 100, black, white and greys, in every
    /// material and mode.
    fn every_glass() -> Vec<Settings> {
        use super::super::Material;
        let colours = super::super::tint::SWATCHES
            .iter()
            .map(|w| (w.color, w.intensity))
            .chain([BLACK, WHITE, SLATE].map(|c| (c, 42)));
        let mut all = Vec::new();
        for (c, own) in colours {
            for i in [own, 0, 100] {
                for m in Mode::ALL {
                    for material in Material::ALL {
                        all.push(Settings {
                            material,
                            ..glass(c, i, m)
                        });
                    }
                }
            }
        }
        all
    }

    #[test]
    fn tinted_sheet_pins_per_shape_mode_and_scale() {
        let glasses = [
            ("ruby 100", ruby as fn(Mode) -> Settings),
            ("slate", |m| glass(SLATE, 53, m)),
            ("black 0", |m| glass(BLACK, 0, m)),
        ];
        let mut got = Vec::new();
        for d in [1, 2] {
            for m in Mode::ALL {
                for (name, s) in &glasses {
                    let l = super::look(&s(m));
                    let key = |part: &str| format!("{name} {m:?} {part} {d}");
                    got.push((key("lozenge"), fnv(&(l.sheet)(&l, &spec(360, 96), d))));
                    let halo = halo_spec(Some(Color::rgb(0xD0, 0x30, 0x30)));
                    got.push((key("halo"), fnv(&(l.sheet)(&l, &halo, d))));
                    got.push((key("bead"), fnv(&(l.bead)(&l, 24, d))));
                }
            }
        }
        crate::pins::check("glass/notify_sheet_tinted", &got);
    }

    #[test]
    fn the_sheet_takes_the_glass_colour_in_either_mode() {
        for m in Mode::ALL {
            let sky = seen(look(m).fill);
            let red = seen(super::look(&ruby(m)).fill);
            assert!(sky.b > sky.r, "{m:?}: Sky's sheet {sky:?} is blue");
            assert!(red.r > red.b + 20, "{m:?}: Ruby's sheet {red:?} is red");
        }
    }

    #[test]
    fn a_neutral_glass_gives_a_grey_sheet() {
        for s in every_glass() {
            let c = s.color;
            if c.r != c.g || c.g != c.b {
                continue;
            }
            let p = seen(super::look(&s).fill);
            let spread = p.r.max(p.g).max(p.b) - p.r.min(p.g).min(p.b);
            assert!(spread <= 6, "{s:?}: sheet {p:?}");
        }
    }

    #[test]
    fn the_inks_read_on_every_glass() {
        for s in every_glass() {
            let l = super::look(&s);
            let p = seen(l.fill);
            let (i, at) = (l.inks, |c: Color| p.contrast(c));
            assert!(
                at(i.title) >= TEXT_CONTRAST
                    && at(i.text) >= TEXT_CONTRAST
                    && at(i.app) >= APP_CONTRAST,
                "{s:?}: sheet {p:?}: title {:.1}, text {:.1}, app {:.1}",
                at(i.title),
                at(i.text),
                at(i.app)
            );
        }
    }

    #[test]
    fn smoked_glass_takes_the_dark_sheet_in_light_mode() {
        let smoked = Settings {
            material: super::super::Material::Smoked,
            ..Settings::default()
        };
        let l = super::look(&smoked);
        assert!(l.dark);
        assert_eq!(l.inks.title, DARK_INKS.title);
    }

    #[test]
    fn sheet_corners_are_clear_of_glass() {
        for m in Mode::ALL {
            let l = look(m);
            let c = (l.sheet)(&l, &spec(360, 96), 1);
            assert_eq!((c.width, c.height), (360 + 56, 96 + 60));
            assert_eq!(
                c.get(M.left, M.top) & 0xFF_FFFF,
                0,
                "{m:?}: outside the 26 px corner only shadow"
            );
            assert!(
                c.get(M.left + 180, M.top + 48) >> 24 > 0,
                "{m:?}: the middle is glass"
            );
        }
    }

    #[test]
    fn the_shadow_lifts_the_sheet_and_ends_inside_the_margin() {
        assert_eq!(margin(SheetShape::Lozenge), Insets::new(28, 20, 28, 40));
        for m in Mode::ALL {
            let l = look(m);
            let c = (l.sheet)(&l, &spec(360, 96), 1);
            let under = c.get(M.left + 180, M.top + 96 + 6) >> 24;
            let above = c.get(M.left + 180, M.top - 6) >> 24;
            assert!(under >= 40, "{m:?}: the shade under the foot is {under}");
            assert!(
                under > 2 * above,
                "{m:?}: deeper under ({under}) than above ({above})"
            );
            let (w, h) = (c.width as i32, c.height as i32);
            let rim = (0..w)
                .flat_map(|x| [(x, 0), (x, h - 1)])
                .chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]));
            assert!(
                rim.into_iter().all(|(x, y)| c.get(x, y) >> 24 <= 1),
                "{m:?}: faded out at the canvas edge"
            );
        }
    }

    #[test]
    fn curved_edges_are_partly_covered_at_scale_2() {
        let l = look(Mode::Light);
        let c = (l.sheet)(&l, &spec(360, 96), 2);
        let row = 2 * M.top + 2;
        assert!(
            (2 * M.left..2 * M.left + 52).any(|x| matches!(c.get(x, row) >> 24, 1..=254)),
            "a soft pixel on the corner's curve"
        );
    }

    fn centre_luma(m: Mode) -> f64 {
        let l = look(m);
        let c = (l.sheet)(&l, &spec(360, 96), 1);
        let grey = premul(Color::rgb(0x80, 0x80, 0x80), 255);
        let (x0, y0) = (M.left + 180 - 20, M.top + 48 - 10);
        let sum: f64 = (y0..y0 + 20)
            .flat_map(|y| (x0..x0 + 40).map(move |x| (x, y)))
            .map(|(x, y)| {
                let p = pack(over(unpack(c.get(x, y)), grey));
                let ch = |sh: u32| f64::from((p >> sh) & 0xFF);
                0.299 * ch(16) + 0.587 * ch(8) + 0.114 * ch(0)
            })
            .sum();
        sum / 800.0
    }

    #[test]
    fn light_and_dark_sheets_differ_and_dark_reads_dark() {
        let (light, dark) = (centre_luma(Mode::Light), centre_luma(Mode::Dark));
        assert!(light > dark + 40.0, "light {light} over dark {dark}");
    }

    #[test]
    fn pill_states_are_distinct() {
        for m in Mode::ALL {
            let l = look(m);
            let h: HashSet<u64> = [State::Normal, State::Hot, State::Pressed, State::Disabled]
                .map(|s| fnv(&(l.pill)(&l, (80, 26), s, 1)))
                .into();
            assert_eq!(h.len(), 4, "{m:?}");
        }
    }

    #[test]
    fn well_pill_close_and_chip_pins_per_mode_and_scale() {
        let states = [State::Normal, State::Hot, State::Pressed, State::Disabled];
        let cases = [1, 2]
            .into_iter()
            .flat_map(|d| [false, true].map(|dark| (dark, d)));
        let got: Vec<_> = cases
            .map(|(dark, d)| {
                let l = look(mode(dark));
                let parts = [Well::Squircle, Well::Round, Well::Badge]
                    .map(|w| (l.well)(&l, w, 46, d))
                    .into_iter()
                    .chain(states.map(|s| (l.pill)(&l, (80, 26), s, d)))
                    .chain(states.map(|s| (l.close)(&l, s, d)))
                    .chain(states[..2].iter().map(|&s| (l.chip)(&l, (90, 28), s, d)));
                let h = parts.fold(0u64, |h, c| h.rotate_left(7) ^ fnv(&c));
                (format!("dark={dark} {d}"), h)
            })
            .collect();
        crate::pins::check("glass/notify_parts", &got);
    }

    #[test]
    fn a_well_centres_on_its_slot_with_its_shadow_below() {
        let l = look(Mode::Light);
        let c = (l.well)(&l, Well::Squircle, 46, 1);
        let pad = (c.width as i32 - 46) / 2;
        assert_eq!(
            (c.width, c.height),
            (46 + 2 * pad as u32, 46 + 2 * pad as u32)
        );
        assert!(pad > 0, "room for the shadow");
        let (mid, foot) = (pad + 23, pad + 46);
        assert!(
            c.get(mid, foot) >> 24 > c.get(mid, pad - 1) >> 24,
            "darker below than above"
        );
    }

    #[test]
    fn the_close_cross_is_inked_in_the_middle() {
        for m in Mode::ALL {
            let l = look(m);
            let c = (l.close)(&l, State::Normal, 2);
            assert_eq!((c.width, c.height), (40, 40));
            let ink = if m == Mode::Light {
                0xFF3A_4250
            } else {
                0xFFE3_E7EE
            };
            assert_eq!(c.get(19, 19), ink, "{m:?}: the cross's middle");
            assert!(c.get(0, 0) >> 24 < 0x10, "{m:?}: a round button");
        }
    }

    #[test]
    fn the_lozenge_corner_steps_radius_26() {
        assert_eq!(corner_radius(&LOZENGE_CORNER), 26.0);
    }

    fn solid(c: Color) -> Canvas {
        let mut k = Canvas::new(48, 48);
        k.fill_rect(Rect::new(0, 0, 48, 48), c);
        k
    }

    const HALO_WELL: Rect = Rect::new(9, -25, 50, 50);

    fn halo_spec(tint: Option<Color>) -> SheetSpec {
        SheetSpec {
            shape: SheetShape::Halo,
            tint,
            breakout: Some(HALO_WELL),
            ..spec(360, 96)
        }
    }

    /// A Halo on a grey glass, so the sheet shows only the icon's wash.
    fn halo_sheet_in(m: Mode, tint: Option<Color>, d: i32) -> Canvas {
        let l = super::look(&glass(Color::rgb(0x80, 0x80, 0x80), 42, m));
        (l.sheet)(&l, &halo_spec(tint), d)
    }

    fn halo_sheet(tint: Option<Color>) -> Canvas {
        halo_sheet_in(Mode::Light, tint, 1)
    }

    /// The sheet's top-left in a Halo canvas at scale 1.
    fn halo_origin() -> (i32, i32) {
        let m = margin(SheetShape::Halo);
        (m.left, m.top - HALO_WELL.y)
    }

    fn over_grey(p: u32) -> (u8, u8, u8) {
        let p = pack(over(unpack(p), premul(Color::rgb(0x80, 0x80, 0x80), 255)));
        ((p >> 16) as u8, (p >> 8) as u8, p as u8)
    }

    fn centre_rgb(tint: Option<Color>) -> (u8, u8, u8) {
        let (x, y) = halo_origin();
        over_grey(halo_sheet(tint).get(x + 180, y + 60))
    }

    #[test]
    fn the_halo_tint_is_the_icon_colour_and_grey_icons_get_none() {
        let look = look(Mode::Light);
        assert_eq!(
            (look.colour)(&solid(Color::rgb(0xD0, 0x30, 0x30))),
            Some(Color::rgb(0xD0, 0x30, 0x30))
        );
        assert_eq!((look.colour)(&solid(Color::rgb(0x80, 0x80, 0x80))), None);
    }

    #[test]
    fn halo_tints_differ_and_untinted_differs_from_tinted() {
        let (red, blue) = (Color::rgb(0xD0, 0x30, 0x30), Color::rgb(0x30, 0x60, 0xD0));
        let hashes: HashSet<u64> = [Some(red), Some(blue), None]
            .map(|t| fnv(&halo_sheet(t)))
            .into();
        assert_eq!(hashes.len(), 3);
        let (r, b) = (centre_rgb(Some(red)), centre_rgb(Some(blue)));
        assert!(r.0 > r.2 && b.2 > b.0, "the wash takes the icon's colour");
        let plain = centre_rgb(None);
        assert!(
            plain.0.abs_diff(plain.2) <= 2,
            "no wash without a tint: {plain:?}"
        );
    }

    #[test]
    fn the_halo_corner_steps_radius_30() {
        assert_eq!(corner_radius(&HALO_CORNER), 30.0);
    }

    #[test]
    fn the_breakout_well_corner_steps_radius_15() {
        assert_eq!(corner_radius(&WELL_CORNER), 15.0);
    }

    #[test]
    fn the_halo_canvas_holds_the_well_and_its_glow() {
        let red = Color::rgb(0xD0, 0x30, 0x30);
        for m in Mode::ALL {
            for d in [1, 2] {
                let c = halo_sheet_in(m, Some(red), d);
                let mm = margin(SheetShape::Halo);
                assert_eq!(
                    (c.width as i32, c.height as i32),
                    (
                        (360 + mm.left + mm.right) * d,
                        (96 + 25 + mm.top + mm.bottom) * d
                    )
                );
                let (w, h) = (c.width as i32, c.height as i32);
                let rim = (0..w)
                    .flat_map(|x| [(x, 0), (x, h - 1)])
                    .chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]));
                assert!(
                    rim.into_iter().all(|(x, y)| c.get(x, y) >> 24 <= 1),
                    "{m:?} x{d}: the glow fades out inside the canvas"
                );
            }
        }
    }

    #[test]
    fn the_glow_above_the_well_is_the_tint_and_white_without_one() {
        let (x, y) = halo_origin();
        let above = (x + HALO_WELL.x + 25, y + HALO_WELL.y - 8);
        let red = halo_sheet(Some(Color::rgb(0xD0, 0x30, 0x30))).get(above.0, above.1);
        let (r, g, b) = ((red >> 16) & 0xFF, (red >> 8) & 0xFF, red & 0xFF);
        assert!(red >> 24 > 30 && r > 2 * g && r > 2 * b, "{red:#010x}");
        let white = halo_sheet(None).get(above.0, above.1);
        let (r, g, b) = ((white >> 16) & 0xFF, (white >> 8) & 0xFF, white & 0xFF);
        assert!(white >> 24 > 15 && r == g && g == b, "{white:#010x}");
        let far = halo_sheet(Some(Color::rgb(0xD0, 0x30, 0x30))).get(above.0, y - 25 - 30);
        assert!(far >> 24 <= 1, "30 px out the glow is gone: {far:#010x}");
    }

    #[test]
    fn the_glow_reaches_far_and_the_well_is_the_washed_glass() {
        let (x, y) = halo_origin();
        let mid = x + HALO_WELL.x + 25;
        for m in Mode::ALL {
            let c = halo_sheet_in(m, Some(Color::rgb(0xD0, 0x30, 0x30)), 1);
            let at = |up: i32| c.get(mid, y + HALO_WELL.y - up) >> 24;
            assert!(at(8) >= 140, "{m:?}: 8 px out the glow is {}", at(8));
            assert!(at(20) >= 30, "{m:?}: 20 px out the glow is {}", at(20));
            let (above, over_sheet) = (
                c.get(mid, y + HALO_WELL.y + 12),
                c.get(mid, y + HALO_WELL.y + 38),
            );
            assert_eq!(
                above, over_sheet,
                "{m:?}: one glass under the well, no glow"
            );
            let (r, _, b) = over_grey(above);
            assert!(
                matches!(above >> 24, 60..=250) && r > b,
                "{m:?}: faint washed glass under the well {above:#010x}"
            );
        }
    }

    #[test]
    fn a_soft_white_ring_hugs_the_well() {
        let (x, y) = halo_origin();
        let mid = y + HALO_WELL.y + 12;
        for m in Mode::ALL {
            for tint in [Some(Color::rgb(0x20, 0x40, 0xA0)), None] {
                let c = halo_sheet_in(m, tint, 1);
                let green = |out: i32| (c.get(x + HALO_WELL.x - out, mid) >> 8) & 0xFF;
                assert!(
                    green(2) >= green(7) + 30,
                    "{m:?} {tint:?}: ring {} past it {}",
                    green(2),
                    green(7)
                );
            }
        }
    }

    #[test]
    fn the_halo_wash_is_heaviest_at_the_top_and_reads_in_both_modes() {
        let (x, y) = halo_origin();
        for m in Mode::ALL {
            let red = halo_sheet_in(m, Some(Color::rgb(0xD0, 0x30, 0x30)), 1);
            let warmth = |dy: i32| {
                let (r, _, b) = over_grey(red.get(x + 250, y + dy));
                i32::from(r) - i32::from(b)
            };
            let (top, foot) = (warmth(6), warmth(90));
            let reads = if m == Mode::Dark { 35 } else { 45 };
            assert!(top >= reads, "{m:?}: the top reads red, r - b = {top}");
            assert!(top >= foot + 20, "{m:?}: top {top}, foot {foot}");
        }
    }

    #[test]
    fn a_dark_tint_deepens_the_glass_rather_than_lighting_it() {
        let (x, y) = halo_origin();
        let luma = |c: &Canvas| {
            let (r, g, b) = over_grey(c.get(x + 250, y + 6));
            299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)
        };
        let plain = luma(&halo_sheet_in(Mode::Dark, None, 1));
        for tint in [Color::rgb(0xD0, 0x30, 0x30), Color::rgb(0x58, 0x65, 0xF2)] {
            let tinted = luma(&halo_sheet_in(Mode::Dark, Some(tint), 1));
            assert!(tinted <= plain, "{tint:?}: {tinted} over {plain}");
        }
    }

    #[test]
    fn the_droplet_corner_steps_radius_34() {
        assert_eq!(corner_radius(&DROPLET_CORNER), 34.0);
    }

    #[test]
    fn the_glass_style_carries_a_notify_look() {
        assert!(
            theme_for(Interface::Glass)
                .look
                .style()
                .unwrap()
                .notify
                .is_some()
        );
        assert!(
            theme_for(Interface::Blue)
                .look
                .style()
                .is_none_or(|s| s.notify.is_none())
        );
    }
}
