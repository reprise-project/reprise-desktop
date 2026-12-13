# Draws Blue's notification-area pictures and writes one strip per picture:
#   crates/reprisekit/src/art/icons/blue/<name>.png
#
# Each strip holds the picture at every size in SIZES, side by side from the
# left, each cell top-aligned in a strip as tall as the largest; `art::icons::Strip` slices
# them. Badges are pictures too, drawn in the full cell over the corner they
# sit in, so the painter lays them over a base at any size.
#
# The look: friendly objects in a slight three-quarter view, lit from the top
# left. Each part is a material (`MATERIALS`): a soft diagonal gradient, light
# at the top left, inside a thin outline in a darker shade of its own hue.
# Boxes show a lighter top face and a darker right side. Every picture casts a
# soft shadow down and to the right, so base pictures keep the cell's bottom
# and right unit clear for it. Pictures are drawn on a 16-unit grid; at each
# size a straight edge snaps to a whole device pixel and the outline is a
# whole number of device pixels wide (`outline_px`).
#
# Run from the repository root (needs rsvg-convert):
#   python3 -I scripts/blue-tray/build.py [--svg DIR] [--out DIR]
# The PNGs in the tree came from rsvg-convert 2.63.4; another librsvg may
# anti-alias differently, which the `blue/trayart` pins show.
import math
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "crates/reprisekit/src/art/icons/blue"

# Up to 128: a 32 px icon (text at 200%) at scale 4.
SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128]
STRIP_H = max(SIZES)


def outline_px(px):
    """The outline's width in device pixels at `px`."""
    return max(1, math.floor(px / 16 + 0.25))


class Pen:
    """Maps the 16-unit grid onto a `px` cell: `X` snaps to whole pixels, `x` doesn't."""

    def __init__(self, px):
        self.px = px
        self.s = px / 16
        self.w = outline_px(px)
        # The outline is w px; a stroke of 2w centred on the edge shows w outside it.
        self.stroke = 2 * self.w

    def X(self, v):
        return round(v * self.s)

    def x(self, v):
        return v * self.s

    def r(self, v):
        return v * self.s


# --- shapes ---------------------------------------------------------------

ARGS = {"M": "xy", "L": "xy", "H": "x", "V": "y", "C": "xyxyxy", "Q": "xyxy", "A": "rr0ffxy", "Z": ""}
TOKEN = re.compile(r"[MLHVCQAZ]|-?\d+(?:\.\d+)?f?")


def path(p, spec):
    """Path `spec` on the unit grid. A number with an `f` suffix is left unsnapped."""
    out = []
    toks = TOKEN.findall(spec)
    i = 0
    cmd = None
    while i < len(toks):
        t = toks[i]
        if t.isalpha():
            cmd = t
            out.append(t)
            i += 1
            if cmd == "Z":
                continue
        for k in ARGS[cmd]:
            v = toks[i]
            i += 1
            free = v.endswith("f")
            n = float(v.rstrip("f"))
            if k in "xy":
                out.append(f"{p.x(n) if free else p.X(n):.3f}")
            elif k == "r":
                out.append(f"{p.r(n):.3f}")
            else:
                out.append(f"{n:g}")
    return ("path", " ".join(out))


def poly(p, pts, snap=True):
    f = p.X if snap else p.x
    return ("path", "M " + " L ".join(f"{f(x):.3f} {f(y):.3f}" for x, y in pts) + " Z")


def rect(p, x0, y0, x1, y1, rad=0.0):
    a, b, c, d = p.X(x0), p.X(y0), p.X(x1), p.X(y1)
    return ("rect", a, b, c - a, d - b, p.r(rad))


def circle(p, cx, cy, r):
    return ("circle", p.x(cx), p.x(cy), p.r(r))


def ellipse(p, cx, cy, rx, ry):
    return ("ellipse", p.x(cx), p.x(cy), p.r(rx), p.r(ry))


def ring(p, cx, cy, r0, r1, a0, a1):
    """An annulus segment from angle `a0` to `a1` (degrees, 0 right, clockwise), ends round."""
    cx, cy = p.x(cx), p.x(cy)
    r0, r1 = p.r(r0), p.r(r1)
    half = (r1 - r0) / 2

    def pt(r, a):
        t = math.radians(a)
        return cx + r * math.cos(t), cy + r * math.sin(t)

    large = 1 if (a1 - a0) % 360 > 180 else 0
    o0, o1 = pt(r1, a0), pt(r1, a1)
    i0, i1 = pt(r0, a1), pt(r0, a0)
    d = (
        f"M {o0[0]:.3f} {o0[1]:.3f} A {r1:.3f} {r1:.3f} 0 {large} 1 {o1[0]:.3f} {o1[1]:.3f} "
        f"A {half:.3f} {half:.3f} 0 0 1 {i0[0]:.3f} {i0[1]:.3f} "
        f"A {r0:.3f} {r0:.3f} 0 {large} 0 {i1[0]:.3f} {i1[1]:.3f} "
        f"A {half:.3f} {half:.3f} 0 0 1 {o0[0]:.3f} {o0[1]:.3f} Z"
    )
    return ("path", d)


def svg_el(shape, attrs):
    kind = shape[0]
    if kind == "path":
        return f'<path d="{shape[1]}" {attrs}/>'
    if kind == "rect":
        _, x, y, w, h, rad = shape
        return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{rad:.3f}" {attrs}/>'
    if kind == "circle":
        _, cx, cy, r = shape
        return f'<circle cx="{cx:.3f}" cy="{cy:.3f}" r="{r:.3f}" {attrs}/>'
    if kind == "ellipse":
        _, cx, cy, rx, ry = shape
        return f'<ellipse cx="{cx:.3f}" cy="{cy:.3f}" rx="{rx:.3f}" ry="{ry:.3f}" {attrs}/>'
    raise ValueError(kind)


# --- materials --------------------------------------------------------------
# Each: the light, middle and shadow tones of its diagonal gradient, then its outline.

MATERIALS = {
    "silver": ("#ffffff", "#d9dde3", "#9aa3ae", "#4a535e"),
    "cream": ("#ffffff", "#f2efe4", "#c9c3b0", "#6a6454"),
    "screen": ("#a9d6ff", "#3f8ae6", "#123f96", "#0e2a5c"),
    "blue": ("#b4dcff", "#3c8ef0", "#1450c0", "#0b3174"),
    "green": ("#c6f59c", "#52c03c", "#1f7f19", "#134f0e"),
    "red": ("#ffb3a3", "#ea4a2f", "#a3170a", "#5a0a03"),
    "gold": ("#fff6b8", "#ffcf3a", "#d48a08", "#704300"),
    "orange": ("#ffdcaa", "#ff9a2e", "#cc5800", "#682a00"),
    "carton": ("#fbe8c0", "#e2b46a", "#a8742c", "#5a3a10"),
    "wood": ("#f4d6a6", "#c99358", "#8a5626", "#4a2a0c"),
    "graphite": ("#8c96a4", "#4b5563", "#262d38", "#151a22"),
    "steel": ("#d6dde6", "#8593a4", "#4a5666", "#1c232d"),
    "moon": ("#ffffff", "#f1f0ff", "#b6b9e6", "#262a78"),
    "sky": ("#ffffff", "#cfe6ff", "#7fb2ec", "#0e3a80"),
    "ghost": ("#f6f8fb", "#dfe3e9", "#bfc6cf", "#7c8590"),
    "pewter": ("#e4e8ee", "#a9b1bc", "#78818d", "#3a424c"),
}

SHADOW = "#0a1a33"
SHADOW_ALPHA = 0.45

# Accents: small parts drawn flat over a material.
WHITE = "#ffffff"
BRASS = "#f2c94a"  # plug contacts
PRINT_INK = "#7a95bf"  # lines on the printer's sheet
KEYPAD = "#c9d0da"
GRILLE = "#9aa3ae"  # the microphone's grille, the phone's small keys
STOP_RED = "#e03a22"  # the mute badge's ring and slash
WARN_INK = "#3a2600"  # the limited badge's mark
KEYHOLE = "#5a3200"
CONTACTS = "#38414d"  # the USB plug's windows
LENS = "#1a2636"
HANDLE = "#ffd75a"  # the door's knob
RUNE_OFF = "#eef1f5"  # Bluetooth's rune while off
CLOCK_INK = "#0e3a80"  # the clock badge's hands


def defs(p):
    def lin(name, stops, x1=0.15, y1=0.0, x2=0.85, y2=1.0):
        st = "".join(f'<stop offset="{o:.3f}" stop-color="{c}"/>' for o, c in stops)
        return f'<linearGradient id="{name}" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}">{st}</linearGradient>'

    grads = []
    for name, (light, mid, dark, _) in MATERIALS.items():
        grads.append(lin(name, [(0, light), (0.45, mid), (1, dark)]))
        # A cylinder or bar lit from above: a bright band a third of the way down.
        grads.append(lin(f"{name}-v", [(0, mid), (0.3, light), (0.55, mid), (1, dark)], 0, 0, 0, 1))
    grads.append(lin("slot", [(0, "#1c2330"), (1, "#3c4758")], 0, 0, 0, 1))
    grads.append(lin("paper", [(0, "#ffffff"), (1, "#e4e8ee")], 0, 0, 0, 1))
    grads.append(
        '<radialGradient id="sheen" cx="0.35" cy="0.3" r="0.6">'
        '<stop offset="0" stop-color="#ffffff" stop-opacity="0.9"/>'
        '<stop offset="1" stop-color="#ffffff" stop-opacity="0"/></radialGradient>'
    )
    d = max(1, round(0.75 * p.s))
    blur = 0.4 * p.s
    grads.append(
        f'<filter id="drop" x="-0.2" y="-0.2" width="1.5" height="1.5" color-interpolation-filters="sRGB">'
        f'<feGaussianBlur in="SourceAlpha" stdDeviation="{blur:.3f}"/>'
        f'<feOffset dx="{d}" dy="{d}" result="o"/>'
        f'<feFlood flood-color="{SHADOW}" flood-opacity="{SHADOW_ALPHA}"/>'
        f'<feComposite in2="o" operator="in"/>'
        f'<feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge></filter>'
    )
    return "<defs>" + "".join(grads) + "</defs>"


def body(p, shapes, mat, fill=None):
    """`shapes` as one body of material `mat`: every outline first, then every fill, so touching parts merge."""
    line = MATERIALS[mat][3]
    fill = fill or f"url(#{mat})"
    o = f'fill="{line}" stroke="{line}" stroke-width="{p.stroke}" stroke-linejoin="round"'
    under = "".join(svg_el(s, o) for s in shapes)
    over = "".join(svg_el(s, f'fill="{fill}"') for s in shapes)
    return under + over


def filled(shapes, fill, extra=""):
    return "".join(svg_el(s, f'fill="{fill}" {extra}') for s in shapes)


def stroked(shapes, color, width, cap="round", extra=""):
    a = f'fill="none" stroke="{color}" stroke-width="{width:.3f}" stroke-linecap="{cap}" stroke-linejoin="round" {extra}'
    return "".join(svg_el(s, a) for s in shapes)


def sheen(p, shape, alpha=0.55):
    """A soft white glow on the top left of a rounded part."""
    return svg_el(shape, f'fill="url(#sheen)" opacity="{alpha}"')


# --- pictures -------------------------------------------------------------
# Each takes a Pen and returns SVG markup for one cell, drawn inside 1..14 so the
# shadow has room.

def monitor(p, x0=4, y0=1, x1=14, y1=10, foot=(6, 12, 13)):
    """A monitor in a slight three-quarter view: bezel, a darker right side, screen and a foot."""
    fx0, fx1, fy = foot
    mid = (x0 + x1) / 2
    stand = [
        rect(p, mid - 1, y1, mid + 1, fy - 1),
        rect(p, fx0, fy - 1, fx1, fy, 0.5),
    ]
    out = body(p, stand, "silver")
    out += body(p, [rect(p, x0, y0, x1, y1, 0.6)], "silver")
    out += filled([rect(p, x1 - 1, y0 + 1, x1, y1)], MATERIALS["silver"][2], 'opacity="0.55"')
    sx0, sy0, sx1, sy1 = x0 + 1, y0 + 1, x1 - 2, y1 - 1
    out += filled([rect(p, sx0, sy0, sx1, sy1)], "url(#screen)")
    # A soft glint across the screen's top left.
    gx0, gy0, gx1, gy1 = p.X(sx0), p.X(sy0), p.X(sx1), p.X(sy1)
    w, h = gx1 - gx0, gy1 - gy0
    out += (
        f'<path d="M {gx0} {gy0} H {gx0 + w * 0.7:.3f} L {gx0 + w * 0.25:.3f} {gy0 + h * 0.75:.3f} '
        f'L {gx0} {gy0 + h * 0.75:.3f} Z" fill="{WHITE}" opacity="0.3"/>'
    )
    return out


def net_wired(p):
    out = monitor(p, 4, 1, 14, 10, (6, 12, 13))
    # A network plug held up to the monitor's bottom left, its cable running down out of it.
    cable = path(p, "M3.5f 11 V14.5f")
    out += stroked([cable], MATERIALS["graphite"][3], max(2.0, 2.2 * p.s), cap="butt")
    out += stroked([cable], MATERIALS["graphite"][1], max(0.9, 1.0 * p.s), cap="butt")
    plug = path(p, "M1 7 H6 V10.5f L5 12 H2 L1 10.5f Z")
    out += body(p, [plug], "blue")
    if p.px >= 24:
        out += filled([path(p, f"M{x}f 7 H{x + 0.6}f V8.4f H{x}f Z") for x in (2.1, 3.2, 4.3)], BRASS)
    else:
        out += filled([rect(p, 2, 7, 5, 8)], BRASS)
    return out


BAR_X = [2, 5, 8, 11]
BAR_TOP = [11, 8, 5, 2]


def wireless(lit_n):
    def draw(p):
        out = ""
        for i, (x, top) in enumerate(zip(BAR_X, BAR_TOP)):
            bar = rect(p, x, top, x + 2, 14, 0.4)
            if i < lit_n:
                out += body(p, [bar], "green", fill="url(#green-v)")
            else:
                out += body(p, [bar], "ghost", fill="url(#ghost-v)")
        return out

    return draw


def speaker(p):
    """A grey speaker in three-quarter view: a box at the back, a cone opening to the right."""
    box = rect(p, 1, 5, 4, 11, 0.4)
    cone = path(p, "M3 5 L7.5 1.5 V14.5 L3 11 Z")
    out = body(p, [box, cone], "silver")
    # The cone's mouth, seen from the front left.
    out += body(p, [ellipse(p, 7.5, 8, 1.0, 6.4)], "silver")
    if p.px >= 24:
        out += filled([ellipse(p, 7.7, 8, 0.5, 4.8)], MATERIALS["silver"][2], 'opacity="0.8"')
    return out


def volume(waves):
    def draw(p):
        out = speaker(p)
        # Waves a whole unit wide, two units apart, so neighbours share one outline.
        if p.px >= 24:
            arcs = [ring_arc(p, 6.5, 8, r, a) for r, a in [(3.5, 50), (5.5, 48), (7.5, 50)][:waves]]
        else:
            # Small: upright strokes through pixel centres, their ends bent back, so they stay crisp.
            arcs = [wave_bracket(p, 10 + 2 * k, [3, 4, 5][k]) for k in range(waves)]
        if arcs:
            line, light = MATERIALS["sky"][3], MATERIALS["sky"][1]
            out += stroked(arcs, line, p.s + p.stroke)
            out += stroked(arcs, light, p.s)
            out += stroked(arcs, WHITE, 0.5 * p.s, extra='opacity="0.7"') if p.px >= 32 else ""
        return out

    return draw


def wave_bracket(p, col, h):
    """A wave in device pixel column `col` (at 16 px), `h` pixels either side of the middle."""
    x = (p.X(col) + 0.5)
    t, b = p.X(8 - h), p.X(8 + h)
    return ("path", f"M {x - 1:.3f} {t - 1:.3f} L {x:.3f} {t:.3f} V {b:.3f} L {x - 1:.3f} {b + 1:.3f}")


def ring_arc(p, cx, cy, r, a):
    """An arc of radius `r` from `-a` to `a` degrees around (`cx`, `cy`)."""
    t = math.radians(a)
    x0, y0 = p.x(cx + r * math.cos(t)), p.x(cy - r * math.sin(t))
    x1, y1 = p.x(cx + r * math.cos(t)), p.x(cy + r * math.sin(t))
    return ("path", f"M {x0:.3f} {y0:.3f} A {p.r(r):.3f} {p.r(r):.3f} 0 0 1 {x1:.3f} {y1:.3f}")


def bluetooth(on):
    def draw(p):
        oval = path(p, "M7.5f 1 C11.4f 1 12.5f 3.4f 12.5f 7.5f C12.5f 11.6f 11.4f 14 7.5f 14 C3.6f 14 2.5f 11.6f 2.5f 7.5f C2.5f 3.4f 3.6f 1 7.5f 1 Z")
        out = body(p, [oval], "blue" if on else "pewter")
        out += sheen(p, ellipse(p, 6, 4.5, 3.5, 3), 0.7)
        rune = path(p, "M4.5f 5 L9.5f 10 L7.5f 12 L7.5f 3 L9.5f 5 L4.5f 10")
        ink = WHITE if on else RUNE_OFF
        out += stroked([rune], ink, max(1.0, 1.15 * p.s), cap="round")
        return out

    return draw


def battery(level, mat="green"):
    """A cell lying on its side, lit from above, charge filling it from the left."""

    def draw(p):
        shell = [rect(p, 1, 4, 13, 12, 1.2), rect(p, 13, 6, 14, 10, 0.3)]
        out = body(p, shell, "silver", fill="url(#silver-v)")
        out += filled([rect(p, 2, 5, 12, 11, 0.6)], "url(#slot)")
        if level:
            right = 2 + 10 * level / 4
            out += filled([rect(p, 2, 5, right, 11, 0.6)], f"url(#{mat}-v)")
        return out

    return draw


def power_ac(p):
    cord = path(p, "M8 10 C8 13 10 13.5f 13 13.5f")
    out = stroked([cord], MATERIALS["graphite"][3], 2.2 * p.s if p.px >= 24 else 2.0)
    out += stroked([cord], MATERIALS["graphite"][1], 1.0 * p.s if p.px >= 24 else 0.9)
    prongs = [rect(p, 5, 1, 6, 4), rect(p, 9, 1, 10, 4)]
    out += body(p, prongs, "gold", fill="url(#gold-v)")
    plug = path(p, "M3 4 H12 V7 C12 9.2f 10.4f 10.5f 8.5f 10.5f H6.5f C4.6f 10.5f 3 9.2f 3 7 Z")
    out += body(p, [plug], "cream")
    out += filled([rect(p, 4, 4, 11, 5)], WHITE, 'opacity="0.7"')
    return out


def phone(p):
    out = body(p, [rect(p, 4, 1, 11, 14, 1.2)], "steel")
    out += filled([rect(p, 5, 2, 10, 7)], "url(#screen)")
    out += filled([rect(p, 5, 2, 10, 4)], WHITE, 'opacity="0.25"')
    if p.px >= 20:
        keys = []
        for row in range(2):
            for col in range(3):
                x = 5 + 1.75 * col
                y = 8.5 + 2.2 * row
                keys.append(rect(p, x, y, x + 1.2, y + 1.3, 0.2))
        out += filled(keys, KEYPAD)
    else:
        out += filled([rect(p, 5, 8, 10, 9), rect(p, 5, 10, 10, 11), rect(p, 5, 12, 10, 13)], GRILLE)
    return out


def printer(p):
    paper = rect(p, 4, 1, 11, 6)
    out = body(p, [paper], "ghost", fill="url(#paper)")
    if p.px >= 24:
        out += filled([rect(p, 5, 2.4, 10, 2.9), rect(p, 5, 3.6, 9, 4.1)], PRINT_INK)
    # The body: a lighter top face over the front, a darker right side.
    top = poly(p, [(2, 7), (3, 5), (13, 5), (14, 7)])
    front = rect(p, 1, 7, 14, 12, 0.6)
    out += body(p, [top, front], "cream")
    out += filled([top], WHITE, 'opacity="0.6"')
    out += filled([rect(p, 3, 9, 12, 10)], "url(#slot)")
    out += filled([circle(p, 12, 8, 0.75)], "url(#green)")
    tray = poly(p, [(3, 12), (12, 12), (13, 14), (2, 14)])
    out += body(p, [tray], "ghost", fill="url(#paper)")
    return out


def update(p):
    """An open carton with an arrow coming down into it."""
    box = poly(p, [(2, 8), (13, 8), (13, 14), (2, 14)])
    out = body(p, [box], "carton")
    flaps = [poly(p, [(2, 8), (0.5, 6), (5, 6), (6, 8)]), poly(p, [(13, 8), (14.5, 6), (10, 6), (9, 8)])]
    out += body(p, flaps, "carton", fill=MATERIALS["carton"][0])
    out += filled([rect(p, 6, 8, 9, 9)], MATERIALS["carton"][2])
    arrow = path(p, "M5.5 1 H9.5 V5 H12 L7.5 10 L3 5 H5.5 Z")
    out += body(p, [arrow], "green")
    out += filled([rect(p, 6, 1.5, 7, 5)], WHITE, 'opacity="0.5"')
    return out


def restart(p):
    """A green ring turning clockwise from the right round to the top, its head pointing on."""
    shapes = [ring(p, 7.5, 8, 3.5, 6.0, -5, 265), path(p, "M7.5f 0.6f L12.6f 3.9f L7.5f 7.4f Z")]
    out = body(p, shapes, "green")
    out += sheen(p, ellipse(p, 5, 5, 3.5, 3), 0.6)
    return out


def log_off(p):
    frame = rect(p, 2, 1, 10, 14, 0.4)
    out = body(p, [frame], "wood")
    out += filled([rect(p, 3, 2, 9, 14)], "url(#slot)")
    door = path(p, "M3 2 L7 3.2f V14.6f L3 14 Z")
    out += body(p, [door], "wood")
    out += filled([circle(p, 6, 8.5, 0.5)], HANDLE)
    arrow = path(p, "M7.5 6.5 H10.5 V4 L14 7.75f L10.5 11.5 V9 H7.5 Z")
    out += body(p, [arrow], "green")
    return out


def usb_stick(p):
    plug = rect(p, 5, 1, 10, 5)
    out = body(p, [plug], "silver", fill="url(#silver-v)")
    if p.px >= 20:
        out += filled([rect(p, 6, 2, 7, 3), rect(p, 8, 2, 9, 3)], CONTACTS)
    stick = rect(p, 3, 5, 12, 14, 1.2)
    out += body(p, [stick], "blue")
    out += filled([rect(p, 4, 6, 6, 13, 0.6)], WHITE, 'opacity="0.35"')
    return out


# Sticky keys: four caps in reading order Shift, Ctrl, Alt, Super.
CAPS = [(1, 1), (8, 1), (1, 8), (8, 8)]


def cap(p, i, mat):
    """A key cap from the front: a deep lower lip under a lighter top face."""
    x, y = CAPS[i]
    out = body(p, [rect(p, x, y, x + 6, y + 6, 0.8)], mat)
    out += filled([rect(p, x + 1, y, x + 5, y + 4, 0.5)], MATERIALS[mat][0], 'opacity="0.85"')
    return out


def sticky(p):
    return "".join(cap(p, i, "cream") for i in range(4))


def sticky_held(i):
    def draw(p):
        return cap(p, i, "blue")

    return draw


def key(p):
    """One key cap for SlowKeys and BounceKeys, a clock badge over its bottom right."""
    out = body(p, [rect(p, 1, 1, 12, 12, 1.4)], "cream")
    out += filled([rect(p, 2.5, 1, 10.5, 8.5, 1.0)], MATERIALS["cream"][0], 'opacity="0.85"')
    return out


def mouse_body(p):
    return path(p, "M7.5f 1 C11.1f 1 12.5f 3.2f 12.5f 6.5f V9.5f C12.5f 12.7f 10.5f 14 7.5f 14 C4.5f 14 2.5f 12.7f 2.5f 9.5f V6.5f C2.5f 3.2f 3.9f 1 7.5f 1 Z")


MOUSE_BUTTONS = {
    "left": "M7 1.5f C4.6f 1.7f 3.1f 3.4f 3 6.5f V7 H7 Z",
    "middle": "M6.5f 2.5 H8.5f V5.5 H6.5f Z",
    "right": "M8 1.5f C10.4f 1.7f 11.9f 3.4f 12 6.5f V7 H8 Z",
}


def mouse(p):
    out = body(p, [mouse_body(p)], "cream")
    seam = path(p, "M2.9f 7.5 H12.1f M7.5f 1.3f V7.5")
    out += stroked([seam], MATERIALS["cream"][3], max(0.9, 0.8 * p.s), cap="butt")
    out += body(p, [rect(p, 6.75, 2.6, 8.25, 5.4, 0.7)], "graphite")
    out += sheen(p, ellipse(p, 5, 4, 2.5, 2.5), 0.6)
    return out


def mouse_button(button, held):
    def draw(p):
        shape = path(p, MOUSE_BUTTONS[button])
        return filled([shape], "url(#blue)", "" if held else 'opacity="0.55"')

    return draw


def ray(p, cx, cy, a):
    """A ray: a short capsule along angle `a`."""
    hl, hw = 1.2, 0.7
    dx, dy = math.cos(a), math.sin(a)
    nx, ny = -dy, dx
    pts = [
        (cx - dx * hl + nx * hw, cy - dy * hl + ny * hw),
        (cx + dx * hl + nx * hw, cy + dy * hl + ny * hw),
        (cx + dx * hl - nx * hw, cy + dy * hl - ny * hw),
        (cx - dx * hl - nx * hw, cy - dy * hl - ny * hw),
    ]
    return poly(p, pts, snap=False)


def sun(warm):
    def draw(p):
        rays = []
        for k in range(8):
            a = math.radians(k * 45)
            rays.append(ray(p, 7.5 + 5.2 * math.cos(a), 7.5 + 5.2 * math.sin(a), a))
        mat = "orange" if warm else "gold"
        out = body(p, rays, mat)
        out += body(p, [circle(p, 7.5, 7.5, 3.4)], mat)
        out += sheen(p, circle(p, 6.5, 6.5, 2.2), 0.8)
        return out

    return draw


def bell(p):
    shell = path(p, "M7.5f 2 C10.4f 2 11.5f 4.1f 11.5f 7 V9.5f L13.5f 12 H1.5f L3.5f 9.5f V7 C3.5f 4.1f 4.6f 2 7.5f 2 Z")
    clapper = circle(p, 7.5, 13, 1.5)
    knob = circle(p, 7.5, 1.8, 1.0)
    out = body(p, [clapper, knob, shell], "gold")
    out += filled([rect(p, 1.5, 11, 13.5, 12)], MATERIALS["gold"][2], 'opacity="0.7"')
    out += sheen(p, ellipse(p, 6, 5.5, 2, 3), 0.75)
    return out


def recording(p):
    disc = circle(p, 7.5, 7.5, 6.3)
    out = body(p, [disc], "red")
    out += sheen(p, ellipse(p, 6, 5, 4, 3.2), 0.6)
    out += filled([rect(p, 5, 5, 10, 10, 0.6)], WHITE)
    return out


def screen_share(p):
    return monitor(p, 1, 1, 14, 11, (4, 11, 14))


def microphone(p):
    holder = ring(p, 7.5, 6.5, 4.0, 5.3, 0, 180)
    stem = rect(p, 6.5, 11, 8.5, 13)
    base = rect(p, 4, 13, 11, 14, 0.4)
    out = body(p, [holder, stem, base], "silver")
    capsule = rect(p, 4.5, 1, 10.5, 9.5, 3.0)
    out += body(p, [capsule], "steel")
    if p.px >= 20:
        grille = [rect(p, 5.5, y, 9.5, y + 0.5) for y in (3, 4.5, 6)]
        out += filled(grille, GRILLE, 'opacity="0.8"')
    out += sheen(p, ellipse(p, 6, 3.5, 1.5, 2.2), 0.6)
    return out


def camera(p):
    neck = rect(p, 6.5, 10, 8.5, 12)
    base = path(p, "M3.5f 14 C3.5f 12.4f 5.1f 12 7.5f 12 C9.9f 12 11.5f 12.4f 11.5f 14 Z")
    head = circle(p, 7.5, 6, 5.2)
    out = body(p, [neck, base, head], "silver")
    out += sheen(p, ellipse(p, 5.5, 3.5, 2.5, 2), 0.8)
    out += filled([circle(p, 7.5, 6, 2.9)], LENS)
    out += filled([circle(p, 7.5, 6, 2.0)], "url(#screen)")
    out += filled([circle(p, 6.7, 5.2, 0.7)], WHITE, 'opacity="0.9"')
    if p.px >= 24:
        out += filled([circle(p, 11, 3, 0.6)], "url(#red)")
    return out


def location(p):
    pin = path(p, "M7.5f 14 C6.1f 11.4f 2.5f 8.4f 2.5f 5.5f C2.5f 2.7f 4.7f 1 7.5f 1 C10.3f 1 12.5f 2.7f 12.5f 5.5f C12.5f 8.4f 8.9f 11.4f 7.5f 14 Z")
    out = body(p, [pin], "red")
    out += filled([circle(p, 7.5, 5.5, 2.0)], WHITE)
    out += sheen(p, ellipse(p, 5.5, 3.5, 2.2, 1.8), 0.6)
    return out


# --- badges: drawn in the cell's bottom right --------------------------------

def badge_disc(p, mat, cx=11.5, cy=11.5, r=3.5):
    out = body(p, [circle(p, cx, cy, r)], mat)
    if p.px >= 24:
        out += sheen(p, ellipse(p, cx - 1, cy - 1.3, 2.2, 1.6), 0.7)
    return out


def pixels(p, rows, x0, y0, fill=WHITE):
    """A small glyph drawn a unit per `#` from (`x0`, `y0`): crisp where a stroked one would blur."""
    cells = [rect(p, x0 + i, y0 + j, x0 + i + 1, y0 + j + 1) for j, row in enumerate(rows) for i, ch in enumerate(row) if ch == "#"]
    return filled(cells, fill)


# Glyphs over a badge disc's 5x5 middle at 16 to 20 px.
SMALL = {
    "error": ["#...#", ".#.#.", "..#..", ".#.#.", "#...#"],
    "check": ["....#", "...#.", "#.#..", ".#...", "....."],
    "urgent": ["..#..", "..#..", "..#..", ".....", "..#.."],
    "busy": [".....", ".....", "#.#.#", ".....", "....."],
    "clock": ["..#..", "..#..", "..###", ".....", "....."],
}


def badge_glyph(p, mat, small, big):
    out = badge_disc(p, mat)
    if p.px < 24:
        return out + pixels(p, SMALL[small], 9, 9)
    return out + big


def badge_error(p):
    x = path(p, "M10.1f 10.1f L12.9f 12.9f M12.9f 10.1f L10.1f 12.9f")
    return badge_glyph(p, "red", "error", stroked([x], WHITE, 1.1 * p.s))


def badge_check(p):
    v = path(p, "M9.8f 11.6f L11.1f 12.9f L13.3f 10.2f")
    return badge_glyph(p, "green", "check", stroked([v], WHITE, 1.1 * p.s))


def badge_urgent(p):
    mark = filled([rect(p, 11, 9, 12, 12, 0.2), rect(p, 11, 13, 12, 14, 0.2)], WHITE)
    return badge_glyph(p, "red", "urgent", mark)


def badge_busy(p):
    dots = filled([circle(p, x, 11.5, 0.62) for x in (10, 11.5, 13)], WHITE)
    return badge_glyph(p, "blue", "busy", dots)


def badge_mute(p):
    """A red ring with a slash across it, on white."""
    if p.px < 24:
        out = body(p, [circle(p, 11.5, 11.5, 3.5)], "red", fill=STOP_RED)
        return out + pixels(p, [".###.", "#.###", "##.##", "###.#", ".###."], 9, 9)
    out = body(p, [circle(p, 11.5, 11.5, 3.5)], "red", fill=WHITE)
    w = 1.0 * p.s
    out += svg_el(circle(p, 11.5, 11.5, 3.0), f'fill="none" stroke="{STOP_RED}" stroke-width="{w:.3f}"')
    out += stroked([path(p, "M9.3f 9.3f L13.7f 13.7f")], STOP_RED, w, cap="butt")
    return out


def badge_limited(p):
    tri = path(p, "M11.5f 8 L15 15 H8 Z")
    out = body(p, [tri], "gold")
    out += filled([rect(p, 11, 10, 12, 13), rect(p, 11, 13.6, 12, 14.6)], WARN_INK) if p.px >= 24 else pixels(p, ["#", "#", "#", ".", "#"], 11, 10, WARN_INK)
    return out


def badge_lock(p):
    shackle = ring(p, 12, 11, 1.4, 2.4, 180, 360)
    legs = [rect(p, 9.6, 11, 10.6, 12), rect(p, 13.4, 11, 14.4, 12)]
    out = body(p, [shackle] + legs, "silver")
    out += body(p, [rect(p, 9, 11.5, 15, 15, 0.6)], "gold")
    out += filled([rect(p, 11.6, 12.6, 12.4, 14)], KEYHOLE)
    return out


def badge_bolt(p):
    """A lightning bolt over the bottom right, leaving a battery's charge on the left in view."""
    bolt = path(p, "M12.5f 5 L8 10.5f H11 L9.5f 15 L14.5f 9 H11.5f Z")
    return body(p, [bolt], "gold")


def badge_moon(p):
    moon = path(p, "M13 8.6f C10.8f 8.8f 9.2f 10.5f 9.2f 12.2f C9.2f 14 10.8f 15.4f 12.6f 15.4f C13.9f 15.4f 15 14.8f 15.6f 13.8f C13.6f 14.1f 11.8f 12.4f 12.1f 10.4f C12.2f 9.6f 12.5f 9 13 8.6f Z")
    return body(p, [moon], "moon")


def badge_rec(p):
    return badge_disc(p, "red")


# Digits on a 3x5 grid: rows top to bottom, bit 2 the left column.
DIGITS = {
    "0": [7, 5, 5, 5, 7], "1": [2, 6, 2, 2, 7], "2": [7, 1, 7, 4, 7], "3": [7, 1, 7, 1, 7],
    "4": [5, 5, 7, 1, 1], "5": [7, 4, 7, 1, 7], "6": [7, 4, 7, 5, 7], "7": [7, 1, 2, 2, 2],
    "8": [7, 5, 7, 5, 7], "9": [7, 5, 7, 1, 7], "+": [0, 2, 7, 2, 0],
}


def badge_clock(p):
    """A white clock face, its hands at three o'clock."""
    out = badge_disc(p, "sky", r=3.6)
    if p.px < 24:
        return out + pixels(p, SMALL["clock"], 9, 9, CLOCK_INK)
    hands = path(p, "M11.5f 9.4f V11.5f H13.4f")
    return out + stroked([hands], CLOCK_INK, 1.0 * p.s)


def badge_count(text):
    def draw(p):
        w = 4 * len(text) + 1
        x0, y0 = 15 - w, 8
        out = body(p, [rect(p, x0, y0, 15, 15, 2.0)], "red")
        cells = []
        for k, ch in enumerate(text):
            for row, bits in enumerate(DIGITS[ch]):
                for col in range(3):
                    if bits & (4 >> col):
                        x = x0 + 1 + 4 * k + col
                        y = y0 + 1 + row
                        cells.append(rect(p, x, y, x + 1, y + 1))
        return out + filled(cells, WHITE)

    return draw


PICTURES = {
    "net-wired": net_wired,
    **{f"net-wireless-{n}": wireless(n) for n in range(5)},
    **{f"volume-{n}": volume(n) for n in range(4)},
    "bluetooth-on": bluetooth(True),
    "bluetooth-off": bluetooth(False),
    **{f"battery-{n}": battery(n) for n in range(5)},
    "battery-low": battery(1, "gold"),
    "battery-critical": battery(1, "red"),
    "power-ac": power_ac,
    "phone": phone,
    "printer": printer,
    "update": update,
    "restart": restart,
    "log-off": log_off,
    "usb-stick": usb_stick,
    "sticky": sticky,
    **{f"sticky-{k}": sticky_held(i) for i, k in enumerate(["shift", "ctrl", "alt", "super"])},
    "mouse": mouse,
    "key": key,
    **{f"mouse-{b}-{s}": mouse_button(b, s == "held") for b in MOUSE_BUTTONS for s in ("picked", "held")},
    "sun": sun(False),
    "sun-warm": sun(True),
    "bell": bell,
    "recording": recording,
    "screen": screen_share,
    "microphone": microphone,
    "camera": camera,
    "location": location,
    "badge-error": badge_error,
    "badge-check": badge_check,
    "badge-urgent": badge_urgent,
    "badge-busy": badge_busy,
    "badge-mute": badge_mute,
    "badge-limited": badge_limited,
    "badge-lock": badge_lock,
    "badge-bolt": badge_bolt,
    "badge-moon": badge_moon,
    "badge-rec": badge_rec,
    "badge-clock": badge_clock,
    **{f"badge-count-{n}": badge_count(str(n)) for n in range(1, 10)},
    "badge-count-many": badge_count("9+"),
}

# Overlays drawn into a base's cell without a shadow of their own: a held key or mouse button.
NO_SHADOW = {n for n in PICTURES if n.startswith(("mouse-", "sticky-"))}


def strip_svg(name, draw):
    width = sum(SIZES)
    cells = []
    x = 0
    for px in SIZES:
        p = Pen(px)
        art = draw(p)
        if name not in NO_SHADOW:
            art = f'<g filter="url(#drop)">{art}</g>'
        cells.append(f'<svg x="{x}" y="0" width="{px}" height="{px}" viewBox="0 0 {px} {px}">{defs(p)}{art}</svg>')
        x += px
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{STRIP_H}" '
        f'viewBox="0 0 {width} {STRIP_H}">{"".join(cells)}</svg>'
    )


def main():
    args = sys.argv[1:]
    svg_dir = None
    out = OUT
    while args:
        flag, val = args[0], args[1]
        args = args[2:]
        if flag == "--svg":
            svg_dir = Path(val)
            svg_dir.mkdir(parents=True, exist_ok=True)
        elif flag == "--out":
            out = Path(val)
    out.mkdir(parents=True, exist_ok=True)
    for name, draw in PICTURES.items():
        svg = strip_svg(name, draw)
        if svg_dir:
            (svg_dir / f"{name}.svg").write_text(svg)
        png = subprocess.run(["rsvg-convert", "-f", "png"], input=svg.encode(), capture_output=True, check=True).stdout
        (out / f"{name}.png").write_bytes(png)


if __name__ == "__main__":
    main()
