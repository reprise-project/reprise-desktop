# Draws Glass's notification-area pictures and writes one strip per picture:
#   crates/reprisekit/src/art/icons/glass/<name>.png
#
# Each strip holds the picture at every size in SIZES, side by side from the
# left, each cell top-aligned in a strip as tall as the largest; `art::icons::Strip` slices
# them. Badges are pictures too, drawn in the full cell over the corner they
# sit in, so the painter lays them over a base at any size.
#
# The look: a near-white body with a crisp dark outline filling the cell, lit
# from the top with a glossy break at mid-height. Every picture is drawn on a
# 16-unit grid; at each size a straight edge snaps to a whole device pixel
# and the outline is a whole number of device pixels wide (`outline_px`), so a
# 16 px picture stays crisp and 32 px is the same drawing at twice the
# resolution.
#
# Run from the repository root (needs rsvg-convert):
#   python3 -I scripts/glass-tray/build.py [--svg DIR]
# The PNGs in the tree came from rsvg-convert 2.63.4; another librsvg may
# anti-alias differently, which the `glass/trayart` pins show.
import math
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "crates/reprisekit/src/art/icons/glass"

# Up to 128: a 32 px icon (text at 200%) at scale 4.
SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128]
STRIP_H = max(SIZES)

OUTLINE = "#0b1420"
OUTLINE_ALPHA = 0.88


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
        kinds = ARGS[cmd]
        for k in kinds:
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


def rect(p, x0, y0, x1, y1, rad=0.0):
    a, b, c, d = p.X(x0), p.X(y0), p.X(x1), p.X(y1)
    return ("rect", a, b, c - a, d - b, p.r(rad))


def circle(p, cx, cy, r):
    return ("circle", p.x(cx), p.x(cy), p.r(r))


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
    raise ValueError(kind)


# --- paint ----------------------------------------------------------------

def outlined(p, shapes, fill="url(#white)", outline=OUTLINE, alpha=OUTLINE_ALPHA):
    """`shapes` as one body: every outline first, then every fill, so touching parts merge."""
    o = f'fill="{outline}" stroke="{outline}" stroke-width="{p.stroke}" stroke-linejoin="round"'
    under = "".join(svg_el(s, o) for s in shapes)
    over = "".join(svg_el(s, f'fill="{fill}"') for s in shapes)
    return f'<g opacity="{alpha}">{under}</g>{over}'


def filled(shapes, fill, extra=""):
    return "".join(svg_el(s, f'fill="{fill}" {extra}') for s in shapes)


def stroked(shapes, color, width, cap="round"):
    a = f'fill="none" stroke="{color}" stroke-width="{width:.3f}" stroke-linecap="{cap}" stroke-linejoin="round"'
    return "".join(svg_el(s, a) for s in shapes)


def defs(p):
    """Gradients: `white` spans the cell so every body shares one light; the others fit their shape."""
    top, mid, bottom = p.x(1), p.x(8), p.x(15)
    span = bottom - top
    m = (mid - top) / span

    def lin(name, stops, box=True):
        st = "".join(f'<stop offset="{o:.3f}" stop-color="{c}"/>' for o, c in stops)
        if box:
            return f'<linearGradient id="{name}" x1="0" y1="0" x2="0" y2="1">{st}</linearGradient>'
        return (
            f'<linearGradient id="{name}" gradientUnits="userSpaceOnUse" x1="0" y1="{top:.3f}" '
            f'x2="0" y2="{bottom:.3f}">{st}</linearGradient>'
        )

    def gloss(top_c, top_mid, low_mid, low_c):
        return [(0, top_c), (0.48, top_mid), (0.52, low_mid), (1, low_c)]

    return "<defs>" + "".join(
        [
            lin("white", [(0, "#ffffff"), (m - 0.02, "#f3f6fa"), (m + 0.02, "#dfe5ec"), (1, "#c3ccd7")], box=False),
            lin("glyph", [(0, "#ffffff"), (0.48, "#f3f6fa"), (0.52, "#dfe5ec"), (1, "#c3ccd7")]),
            lin("screen", [(0, "#4f7fae"), (0.5, "#1f4670"), (1, "#0d2440")]),
            lin("hollow", [(0, "#ffffff"), (1, "#ffffff")]),
            lin("red", gloss("#ff9c8c", "#f04a36", "#d42614", "#9c0d04")),
            lin("green", gloss("#b6f08a", "#5fc43a", "#3ea422", "#1d6e10")),
            lin("blue", gloss("#9fd3ff", "#3d97ea", "#1c75d4", "#0d4c9c")),
            lin("amber", gloss("#ffe79a", "#ffc23a", "#f5a20e", "#c06a00")),
            lin("yellow", gloss("#fff4b0", "#ffd94a", "#f8c21c", "#d08c00")),
            lin("grey", gloss("#e6e9ed", "#b6bcc4", "#a2a9b2", "#7d848e")),
            lin("indigo", gloss("#c9cdff", "#7a82e8", "#5a62d0", "#353b98")),
            lin("metal", [(0, "#f2f4f6"), (0.5, "#b9c0c8"), (1, "#8b939c")]),
            lin("warm", gloss("#fff2b8", "#ffcf4a", "#ffb21a", "#e07800")),
            lin("cavity", [(0, "#0d1828"), (1, "#26384f")]),
        ]
    ) + "</defs>"


# Badge colours: fill gradient and outline.
BADGE = {
    "red": ("url(#red)", "#4a0602"),
    "green": ("url(#green)", "#0b3a06"),
    "blue": ("url(#blue)", "#062a5c"),
    "yellow": ("url(#yellow)", "#5a3a00"),
    "amber": ("url(#amber)", "#5a3200"),
    "indigo": ("url(#indigo)", "#1a1d5c"),
    "grey": ("url(#grey)", "#2a2f36"),
}


def coloured(p, shapes, colour):
    fill, line = BADGE[colour]
    return outlined(p, shapes, fill=fill, outline=line, alpha=0.95)


def shine(p, shape):
    """A soft white sheen over the top half of a glossy disc or plate."""
    return svg_el(shape, 'fill="#ffffff" opacity="0.28"')


# --- pictures -------------------------------------------------------------
# Each takes a Pen and returns SVG markup for one cell.

def monitor(p, x0=5, x1=15, y0=2, y1=11, neck=(9, 11), base=(7, 13), screen=True):
    parts = [
        rect(p, x0, y0, x1, y1, 0.6),
        rect(p, neck[0], y1, neck[1], 13),
        rect(p, base[0], 13, base[1], 14.5 if p.px >= 32 else 14, 0.3),
    ]
    out = outlined(p, parts)
    if screen:
        sx0, sy0, sx1, sy1 = x0 + 1, y0 + 1, x1 - 1, y1 - 1
        scr = rect(p, sx0, sy0, sx1, sy1)
        out += filled([scr], "url(#screen)")
        # A diagonal glint across the screen's top left.
        gx0, gy0, gx1, gy1 = p.X(sx0), p.X(sy0), p.X(sx1), p.X(sy1)
        w, h = gx1 - gx0, gy1 - gy0
        out += (
            f'<path d="M {gx0} {gy0} H {gx0 + w * 0.72:.3f} L {gx0 + w * 0.3:.3f} {gy0 + h * 0.62:.3f} '
            f'L {gx0} {gy0 + h * 0.62:.3f} Z" fill="#ffffff" opacity="0.22"/>'
        )
    return out


def net_wired(p):
    plug = [
        rect(p, 1, 1, 4, 5, 0.4),
        rect(p, 2, 5, 3, 14),
        rect(p, 2, 13, 7, 14),
    ]
    out = outlined(p, plug)
    # Two contacts on the plug's face.
    out += filled([rect(p, 1.6, 1.5, 2.2, 2.6), rect(p, 2.8, 1.5, 3.4, 2.6)], "#5a6675") if p.px >= 32 else ""
    out += monitor(p)
    return out


BAR_X = [1, 5, 9, 13]
BAR_TOP = [11, 8, 5, 2]


def wireless(lit):
    def draw(p):
        out = ""
        for i, (x, top) in enumerate(zip(BAR_X, BAR_TOP)):
            bar = rect(p, x, top, x + 2, 14, 0.3)
            if i < lit:
                out += outlined(p, [bar])
            else:
                out += outlined(p, [bar], fill="#ffffff", alpha=0.45)
                out += filled([bar], "url(#cavity)", 'opacity="0.55"')
        return out

    return draw


def speaker_body(p):
    return path(p, "M1 6 H3.5 L7.5 2 V14 L3.5 10 H1 Z")


def volume(waves):
    def draw(p):
        out = outlined(p, [speaker_body(p)])
        arcs = [(3.0, 4.6, 48), (5.6, 7.2, 50), (8.2, 9.8, 52)]
        shapes = [ring(p, 6.2, 8, r0, r1, -a, a) for r0, r1, a in arcs[:waves]]
        if shapes:
            out += outlined(p, shapes)
        return out

    return draw


def bluetooth(on):
    def draw(p):
        oval = path(p, "M8.5f 1 C12.7f 1 13.5f 3.4f 13.5f 8 C13.5f 12.6f 12.7f 15 8.5f 15 C4.3f 15 3.5f 12.6f 3.5f 8 C3.5f 3.4f 4.3f 1 8.5f 1 Z")
        out = coloured(p, [oval], "blue" if on else "grey")
        out += shine(p, path(p, "M8.5f 1.6f C11.7f 1.6f 12.8f 3.2f 12.9f 7 L4.1f 7 C4.2f 3.2f 5.3f 1.6f 8.5f 1.6f Z"))
        # Through pixel centres at 16 px, so its 1 px stroke stays crisp.
        rune = path(p, "M5.5f 5.5f L10.5f 10.5f L8.5f 12.5f L8.5f 3.5f L10.5f 5.5f L5.5f 10.5f")
        out += stroked([rune], "#ffffff", max(1.0, 1.15 * p.s), cap="round")
        return out

    return draw


def battery_frame(p):
    return [rect(p, 1, 4, 14, 12, 0.6), rect(p, 14, 6, 15, 10, 0.2)]


def battery(level, colour="green"):
    def draw(p):
        out = outlined(p, battery_frame(p))
        out += filled([rect(p, 2, 5, 13, 11)], "url(#cavity)")
        segs = [(2, 4), (5, 7), (8, 10), (11, 13)]
        if colour == "red":
            fills = [rect(p, 2, 5, 3, 11)]
        else:
            fills = [rect(p, a, 5, b, 11) for a, b in segs[:level]]
        if fills:
            out += filled(fills, f"url(#{colour})")
        return out

    return draw


def power_ac(p):
    parts = [
        rect(p, 6, 1, 7, 5),
        rect(p, 9, 1, 10, 5),
        rect(p, 4, 5, 12, 10, 1.2),
        path(p, "M6 10 H10 L9 12 H7 Z"),
        rect(p, 7, 12, 9, 15),
    ]
    return outlined(p, parts)


def phone(p):
    out = outlined(p, [rect(p, 4, 1, 12, 15, 1.2)])
    out += filled([rect(p, 5, 3, 11, 9)], "url(#screen)")
    out += svg_el(rect(p, 5, 3, 11, 5.5), 'fill="#ffffff" opacity="0.2"')
    keys = []
    for row in range(2):
        for col in range(3):
            keys.append(rect(p, 5 + 2.2 * col, 10.2 + 2.1 * row, 5 + 2.2 * col + 1.4, 10.2 + 2.1 * row + 1.2, 0.2))
    out += filled(keys, "#6b7787")
    return out


def printer(p):
    out = outlined(p, [rect(p, 4, 1, 12, 6)])
    out += outlined(p, [rect(p, 1, 5, 15, 12, 1.0)])
    out += filled([rect(p, 3, 10, 13, 11)], "#1b2533")
    out += outlined(p, [rect(p, 4, 10, 12, 15)])
    out += filled([circle(p, 12.5, 7.5, 0.9)], "url(#green)")
    if p.px >= 24:
        out += filled([rect(p, 5, 11.9, 11, 12.4), rect(p, 5, 13.2, 9.5, 13.7)], "#8a94a1")
    return out


def update(p):
    tray = path(p, "M1 9 H4 L5 11 H11 L12 9 H15 V15 H1 Z")
    out = outlined(p, [tray])
    arrow = path(p, "M6 1 H10 V6 H13 L8 11 L3 6 H6 Z")
    out += coloured(p, [arrow], "blue")
    out += shine(p, path(p, "M6.5f 1.5f H9.5f V6 H6.5f Z"))
    return out


def restart(p):
    """A ring turning clockwise from the right round to the top, its head pointing on."""
    out = outlined(p, [ring(p, 8, 9, 3.6, 5.8, 0, 268), path(p, "M8 1.6f L12.6f 4.7f L8 7.8f Z")])
    return out


def log_off(p):
    door = rect(p, 2, 1, 10, 15, 0.5)
    out = outlined(p, [door])
    out += filled([rect(p, 3, 2, 9, 14)], "url(#cavity)")
    out += filled([path(p, "M3 2 L7 3 V15 L3 14 Z")], "url(#white)")
    arrow = path(p, "M8 6.5 H11 V4 L15 8 L11 12 V9.5 H8 Z")
    out += coloured(p, [arrow], "green")
    return out


def usb_stick(p):
    plug = rect(p, 6, 1, 10, 6)
    body = rect(p, 4, 5, 12, 15, 1.0)
    out = outlined(p, [plug], fill="url(#metal)")
    if p.px >= 24:
        out += filled([rect(p, 7, 2.5, 7.5, 3.5), rect(p, 8.5, 2.5, 9, 3.5)], "#38414d")
    out += outlined(p, [body])
    out += svg_el(rect(p, 6, 7, 10, 9, 0.3), 'fill="#9aa5b3"')
    return out


# Sticky keys: four caps in reading order Shift, Ctrl, Alt, Super.
CAPS = [(1, 1), (9, 1), (1, 9), (9, 9)]


def cap_shape(p, i):
    x, y = CAPS[i]
    return rect(p, x, y, x + 6, y + 6, 1.0)


def sticky(p):
    return outlined(p, [cap_shape(p, i) for i in range(4)]) + "".join(
        svg_el(rect(p, x + 1, y + 4.5, x + 5, y + 5), 'fill="#9aa5b3" opacity="0.7"') if p.px >= 24 else ""
        for x, y in CAPS
    )


def sticky_held(i):
    def draw(p):
        return coloured(p, [cap_shape(p, i)], "blue") + shine(p, rect(p, CAPS[i][0] + 0.6, CAPS[i][1] + 0.6, CAPS[i][0] + 5.4, CAPS[i][1] + 3, 0.8))

    return draw


def key(p):
    """One key cap for SlowKeys and BounceKeys, a clock badge over its bottom right."""
    out = outlined(p, [rect(p, 1, 1, 12, 12, 1.5)])
    if p.px >= 24:
        out += svg_el(rect(p, 2.5, 9.5, 10.5, 10.5), 'fill="#9aa5b3" opacity="0.7"')
    return out


def mouse_body(p):
    return path(p, "M8 1 C11.6f 1 13 3.2f 13 6.5f V10 C13 13.2f 11 15 8 15 C5 15 3 13.2f 3 10 V6.5f C3 3.2f 4.4f 1 8 1 Z")


MOUSE_BUTTONS = {
    "left": "M7.5 1.6f C5 1.8f 3.7f 3.4f 3.6f 6.5f V7 H7.5 Z",
    "middle": "M7 2.5 H9 V6 H7 Z",
    "right": "M8.5 1.6f C11 1.8f 12.3f 3.4f 12.4f 6.5f V7 H8.5 Z",
}


def mouse(p):
    out = outlined(p, [mouse_body(p)])
    seam = path(p, "M3.4f 7.5 H12.6f M8 1.4f V7.5")
    out += stroked([seam], "#5f6b7a", max(0.9, 0.8 * p.s), cap="butt")
    out += outlined(p, [rect(p, 7.2, 2.6, 8.8, 5.4, 0.8)], fill="#9aa5b3", alpha=0.9)
    return out


def mouse_button(button, held):
    def draw(p):
        shape = path(p, MOUSE_BUTTONS[button])
        if held:
            return filled([shape], "url(#blue)")
        return filled([shape], "#7cc0ff", 'opacity="0.85"')

    return draw


def sun(warm):
    def draw(p):
        rays = []
        for k in range(8):
            a = math.radians(k * 45)
            cx, cy = 8 + 5.6 * math.cos(a), 8 + 5.6 * math.sin(a)
            rays.append(ray(p, cx, cy, a))
        body = circle(p, 8, 8, 3.6)
        fill = "url(#warm)" if warm else "url(#white)"
        line = "#5a2c00" if warm else OUTLINE
        return outlined(p, rays + [body], fill=fill, outline=line)

    return draw


def ray(p, cx, cy, a):
    """A ray: a short capsule from radius 5 to 7 along angle `a`."""
    hl, hw = 1.25, 0.65
    dx, dy = math.cos(a), math.sin(a)
    nx, ny = -dy, dx
    pts = [
        (cx - dx * hl + nx * hw, cy - dy * hl + ny * hw),
        (cx + dx * hl + nx * hw, cy + dy * hl + ny * hw),
        (cx + dx * hl - nx * hw, cy + dy * hl - ny * hw),
        (cx - dx * hl - nx * hw, cy - dy * hl - ny * hw),
    ]
    d = "M " + " L ".join(f"{p.x(x):.3f} {p.x(y):.3f}" for x, y in pts) + " Z"
    return ("path", d)


def bell(p):
    body = path(p, "M8 1.5f C10.9f 1.5f 12 3.6f 12 6.5f V9.5f L14 12 H2 L4 9.5f V6.5f C4 3.6f 5.1f 1.5f 8 1.5f Z")
    clapper = circle(p, 8, 13.4, 1.6)
    knob = circle(p, 8, 1.6, 0.9)
    return outlined(p, [clapper, knob, body])


def recording(p):
    disc = circle(p, 8, 8, 6.8)
    out = coloured(p, [disc], "red")
    out += shine(p, path(p, "M2.4f 7 C2.8f 3.6f 5 1.8f 8 1.8f C11 1.8f 13.2f 3.6f 13.6f 7 Z"))
    out += filled([rect(p, 5, 5, 11, 11, 0.6)], "#ffffff")
    return out


def screen_share(p):
    return monitor(p, x0=1, x1=15, y0=2, y1=12, neck=(7, 9), base=(4, 12))


def microphone(p):
    capsule = rect(p, 5, 1, 11, 10, 3.0)
    holder = ring(p, 8, 7, 4.2, 5.6, 0, 180)
    stem = rect(p, 7, 12, 9, 14)
    base = rect(p, 4, 14, 12, 15, 0.4)
    out = outlined(p, [holder, stem, base])
    out += outlined(p, [capsule])
    if p.px >= 20:
        grille = [rect(p, 6, y, 10, y + 0.6) for y in (4, 6)] if p.px < 32 else [rect(p, 6, y, 10, y + 0.5) for y in (3.5, 5, 6.5)]
        out += filled(grille, "#7d8896")
    return out


def camera(p):
    head = circle(p, 8, 6.6, 5.6)
    neck = rect(p, 7, 11, 9, 13)
    base = path(p, "M4 15 C4 13.4f 5.6f 13 8 13 C10.4f 13 12 13.4f 12 15 Z")
    out = outlined(p, [neck, base, head])
    out += filled([circle(p, 8, 6.6, 3.0)], "#1a2636")
    out += filled([circle(p, 8, 6.6, 2.1)], "url(#screen)")
    out += filled([circle(p, 7.1, 5.7, 0.8)], "#ffffff", 'opacity="0.85"')
    out += filled([circle(p, 11.6, 3.6, 0.7)], "url(#red)") if p.px >= 24 else ""
    return out


def location(p):
    pin = path(p, "M8 15 C6.6f 12.4f 3 9.4f 3 6 C3 3.2f 5.2f 1 8 1 C10.8f 1 13 3.2f 13 6 C13 9.4f 9.4f 12.4f 8 15 Z")
    out = outlined(p, [pin])
    out += coloured(p, [circle(p, 8, 6, 2.2)], "blue")
    return out


# --- badges: drawn in the cell's bottom right --------------------------------

def badge_disc(p, colour, cx=11.5, cy=11.5, r=3.5):
    d = circle(p, cx, cy, r)
    return coloured(p, [d], colour) + shine(p, path(p, f"M{cx - r + 0.6}f {cy}f C{cx - r + 0.8}f {cy - r + 0.9}f {cx - 1.2}f {cy - r + 0.5}f {cx}f {cy - r + 0.5}f C{cx + 1.2}f {cy - r + 0.5}f {cx + r - 0.8}f {cy - r + 0.9}f {cx + r - 0.6}f {cy}f Z"))


def badge_error(p):
    out = badge_disc(p, "red")
    x = path(p, "M10.1f 10.1f L12.9f 12.9f M12.9f 10.1f L10.1f 12.9f")
    return out + stroked([x], "#ffffff", max(1.0, 1.1 * p.s))


def badge_check(p):
    out = badge_disc(p, "green")
    v = path(p, "M9.8f 11.6f L11.1f 12.9f L13.3f 10.2f")
    return out + stroked([v], "#ffffff", max(1.0, 1.1 * p.s))


def badge_urgent(p):
    out = badge_disc(p, "red")
    out += filled([rect(p, 11, 9, 12, 12, 0.2), rect(p, 11, 13, 12, 14, 0.2)], "#ffffff")
    return out


def badge_busy(p):
    out = badge_disc(p, "blue")
    dots = [circle(p, x, 11.5, 0.62) for x in (10, 11.5, 13)]
    return out + filled(dots, "#ffffff")


def badge_mute(p):
    d = circle(p, 11.5, 11.5, 3.5)
    out = outlined(p, [d], fill="#ffffff", outline="#4a0602", alpha=0.95)
    out += svg_el(circle(p, 11.5, 11.5, 2.8), f'fill="none" stroke="#d42614" stroke-width="{max(1.0, 1.0 * p.s):.3f}"')
    out += stroked([path(p, "M9.5f 9.5f L13.5f 13.5f")], "#d42614", max(1.0, 1.0 * p.s), cap="butt")
    return out


def badge_limited(p):
    tri = path(p, "M12 8.6f L15.6f 15 H8.4f Z")
    out = coloured(p, [tri], "yellow")
    out += filled([rect(p, 11.5, 10.6, 12.5, 13, 0.2), rect(p, 11.5, 13.5, 12.5, 14.5, 0.2)], "#3a2600")
    return out


def badge_lock(p):
    shackle = ring(p, 12, 11, 1.4, 2.4, 180, 360)
    legs = [rect(p, 9.6, 11, 10.6, 12), rect(p, 13.4, 11, 14.4, 12)]
    body = rect(p, 9, 11.5, 15, 15, 0.6)
    out = coloured(p, [shackle] + legs, "grey")
    out += coloured(p, [body], "amber")
    out += filled([rect(p, 11.6, 12.6, 12.4, 14)], "#5a3200")
    return out


def badge_bolt(p):
    bolt = path(p, "M9.5f 1.5f L4.5f 9 H8 L6.5f 14.5f L11.5f 7 H8 Z")
    return outlined(p, [bolt], fill="url(#yellow)", outline="#3d2a00", alpha=0.95)


def badge_moon(p):
    moon = path(p, "M13 8.6f C10.8f 8.8f 9.2f 10.5f 9.2f 12.2f C9.2f 14 10.8f 15.4f 12.6f 15.4f C13.9f 15.4f 15 14.8f 15.6f 13.8f C13.6f 14.1f 11.8f 12.4f 12.1f 10.4f C12.2f 9.6f 12.5f 9 13 8.6f Z")
    return coloured(p, [moon], "indigo")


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
    d = circle(p, 11.5, 11.5, 3.6)
    out = outlined(p, [d], fill="url(#glyph)", outline="#062a5c", alpha=0.95)
    hands = path(p, "M11.5f 9.4f V11.5f H13.4f")
    return out + stroked([hands], "#062a5c", max(1.0, 1.0 * p.s))


def badge_count(text):
    def draw(p):
        w = 4 * len(text) + 1
        x0, y0 = 15 - w, 8
        pill = rect(p, x0, y0, 15, 15, 2.0)
        out = coloured(p, [pill], "red")
        cells = []
        for k, ch in enumerate(text):
            for row, bits in enumerate(DIGITS[ch]):
                for col in range(3):
                    if bits & (4 >> col):
                        x = x0 + 1 + 4 * k + col
                        y = y0 + 1 + row
                        cells.append(rect(p, x, y, x + 1, y + 1))
        return out + filled(cells, "#ffffff")

    return draw


PICTURES = {
    "net-wired": net_wired,
    **{f"net-wireless-{n}": wireless(n) for n in range(5)},
    "volume-0": volume(0),
    "volume-1": volume(1),
    "volume-2": volume(2),
    "volume-3": volume(3),
    "bluetooth-on": bluetooth(True),
    "bluetooth-off": bluetooth(False),
    **{f"battery-{n}": battery(n) for n in range(5)},
    "battery-low": battery(1, "amber"),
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


def strip_svg(draw):
    width = sum(SIZES)
    cells = []
    x = 0
    for px in SIZES:
        p = Pen(px)
        cells.append(f'<svg x="{x}" y="0" width="{px}" height="{px}" viewBox="0 0 {px} {px}">{defs(p)}{draw(p)}</svg>')
        x += px
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{STRIP_H}" '
        f'viewBox="0 0 {width} {STRIP_H}">{"".join(cells)}</svg>'
    )


def main():
    svg_dir = None
    if sys.argv[1:2] == ["--svg"]:
        svg_dir = Path(sys.argv[2])
        svg_dir.mkdir(parents=True, exist_ok=True)
    OUT.mkdir(parents=True, exist_ok=True)
    for name, draw in PICTURES.items():
        svg = strip_svg(draw)
        if svg_dir:
            (svg_dir / f"{name}.svg").write_text(svg)
        png = subprocess.run(["rsvg-convert", "-f", "png"], input=svg.encode(), capture_output=True, check=True).stdout
        (OUT / f"{name}.png").write_bytes(png)


if __name__ == "__main__":
    main()
