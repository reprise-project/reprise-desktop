# The pen, the shapes and the strip writer of scripts/blue-tray and scripts/glass-tray. Pictures are
# drawn on a 16-unit grid; at each size a straight edge snaps to a whole device pixel.
import math
import re
import subprocess
import sys
from pathlib import Path

ICONS = Path(__file__).resolve().parents[1] / "crates/reprisekit/src/art/icons"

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


def filled(shapes, fill, extra=""):
    return "".join(svg_el(s, f'fill="{fill}" {extra}') for s in shapes)


def stroked(shapes, color, width, cap="round", extra=""):
    a = f'fill="none" stroke="{color}" stroke-width="{width:.3f}" stroke-linecap="{cap}" stroke-linejoin="round" {extra}'
    return "".join(svg_el(s, a) for s in shapes)


# Digits on a 3x5 grid: rows top to bottom, bit 2 the left column.
DIGITS = {
    "0": [7, 5, 5, 5, 7], "1": [2, 6, 2, 2, 7], "2": [7, 1, 7, 4, 7], "3": [7, 1, 7, 1, 7],
    "4": [5, 5, 7, 1, 1], "5": [7, 4, 7, 1, 7], "6": [7, 4, 7, 5, 7], "7": [7, 1, 2, 2, 2],
    "8": [7, 5, 7, 5, 7], "9": [7, 5, 7, 1, 7], "+": [0, 2, 7, 2, 0],
}


def digits(p, text, x0, y0):
    """The filled squares of `text`, its first digit's top left at `x0`, `y0`."""
    cells = []
    for k, ch in enumerate(text):
        for row, bits in enumerate(DIGITS[ch]):
            for col in range(3):
                if bits & (4 >> col):
                    x, y = x0 + 4 * k + col, y0 + row
                    cells.append(rect(p, x, y, x + 1, y + 1))
    return cells


def strip_svg(name, cell):
    width = sum(SIZES)
    cells = []
    x = 0
    for px in SIZES:
        cells.append(f'<svg x="{x}" y="0" width="{px}" height="{px}" viewBox="0 0 {px} {px}">{cell(name, Pen(px))}</svg>')
        x += px
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{STRIP_H}" '
        f'viewBox="0 0 {width} {STRIP_H}">{"".join(cells)}</svg>'
    )


def main(look, names, cell):
    """Writes the strip of each of `names`; `cell(name, pen)` returns the markup of one size."""
    args = dict(zip(sys.argv[1::2], sys.argv[2::2]))
    out = Path(args.get("--out", ICONS / look))
    svg_out = Path(args.get("--svg", out))
    for folder in (out, svg_out):
        folder.mkdir(parents=True, exist_ok=True)
    for name in names:
        svg = strip_svg(name, cell)
        if "--svg" in args:
            (svg_out / f"{name}.svg").write_text(svg)
        png = subprocess.run(["rsvg-convert", "-f", "png"], input=svg.encode(), capture_output=True, check=True).stdout
        (out / f"{name}.png").write_bytes(png)
