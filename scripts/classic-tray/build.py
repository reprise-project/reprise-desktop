# Draws Classic's notification-area pictures and writes one strip per picture:
#   crates/reprisekit/src/art/icons/classic/<name>.png
#
# Each strip holds the picture at every size in SIZES, side by side from the left, each cell
# top-aligned in a strip as tall as the largest; `art::icons::Strip` slices them. Badges are
# pictures too, drawn in the full cell over the corner they sit in.
#
# The pictures are pixel art on PALETTE, every pixel opaque or clear. At 16 px each is a
# character grid drawn by hand, one character per pixel; from 20 to 48 px it is drawn from
# shapes at its own size (`Draw`); past 48 it is a whole-pixel enlargement (`SOURCE`).
#
# Run from the repository root (needs Pillow):
#   python3 -I scripts/classic-tray/build.py [--out DIR]
import math
import sys
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "crates/reprisekit/src/art/icons/classic"

SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128]
STRIP_H = max(SIZES)

# The size each strip cell is drawn from: (grid, factor). 16 px is drawn by hand; 20 to 48 px
# are drawn from shapes at their own size; past 48, a whole-pixel enlargement of 32 or 48.
SOURCE = {
    16: (16, 1),
    20: (20, 1),
    24: (24, 1),
    32: (32, 1),
    40: (40, 1),
    48: (48, 1),
    64: (32, 2),
    96: (48, 2),
    128: (32, 4),
}

# A small palette in the spirit of the 16- and 20-colour system palettes.
BLACK = (0, 0, 0)
DARK = (128, 128, 128)
SILVER = (192, 192, 192)
LIGHT = (223, 223, 223)
WHITE = (255, 255, 255)
NAVY = (0, 0, 128)
BLUE = (0, 0, 255)
TEAL = (0, 128, 128)
CYAN = (0, 255, 255)
SKY = (166, 202, 240)
YELLOW = (255, 255, 0)
OLIVE = (128, 128, 0)
ORANGE = (255, 153, 0)
RED = (255, 0, 0)
MAROON = (128, 0, 0)
LIME = (0, 255, 0)
GREEN = (0, 128, 0)
MINT = (192, 220, 192)

PALETTE = {
    ".": None,
    "k": BLACK,
    "d": DARK,
    "s": SILVER,
    "l": LIGHT,
    "w": WHITE,
    "n": NAVY,
    "b": BLUE,
    "t": TEAL,
    "c": CYAN,
    "a": SKY,
    "y": YELLOW,
    "o": OLIVE,
    "O": ORANGE,
    "r": RED,
    "m": MAROON,
    "g": LIME,
    "G": GREEN,
    "e": MINT,
}


def grid(text):
    """A picture's rows from a block of text, each row one pixel per character."""
    rows = [line.strip() for line in text.strip().splitlines()]
    w = len(rows[0])
    for r in rows:
        assert len(r) == w, f"row {r!r} is {len(r)} wide, not {w}"
        assert all(ch in PALETTE for ch in r), f"row {r!r} has a colour outside the palette"
    return rows


class Pic:
    """A `px` square of palette characters, built by laying grids over each other."""

    def __init__(self, px):
        self.px = px
        self.cells = [["."] * px for _ in range(px)]

    def put(self, rows, x=0, y=0, recolour=None):
        for j, row in enumerate(rows):
            for i, ch in enumerate(row):
                if recolour:
                    ch = recolour.get(ch, ch)
                if ch != "." and 0 <= x + i < self.px and 0 <= y + j < self.px:
                    self.cells[y + j][x + i] = ch
        return self

    def set(self, x, y, ch):
        self.cells[y][x] = ch

    def fill(self, x0, y0, x1, y1, ch):
        """Fills the inclusive rectangle."""
        for y in range(y0, y1 + 1):
            for x in range(x0, x1 + 1):
                self.cells[y][x] = ch
        return self

    def image(self):
        im = Image.new("RGBA", (self.px, self.px), (0, 0, 0, 0))
        for y, row in enumerate(self.cells):
            for x, ch in enumerate(row):
                c = PALETTE[ch]
                if c:
                    im.putpixel((x, y), c + (255,))
        return im


def at(rows, px, x=0, y=0, recolour=None):
    return Pic(px).put(rows, x, y, recolour)


# --- 16 px ----------------------------------------------------------------------------------

MONITOR_16 = grid("""
kkkkkkkkk
kwwwwwwdk
kwctttsdk
kwttttsdk
kwssssgdk
kdddddddk
kkkkkkkkk
...kdk...
.kkkkkkk.
""")


def net_wired_16():
    return at(MONITOR_16, 16, 0, 1).put(MONITOR_16, 7, 7)


def wireless_16(n):
    p = Pic(16)
    for i in range(4):
        x = 1 + 4 * i
        top = 12 - 3 * i
        lit = i < n
        p.fill(x, top, x + 2, 15, "k")
        p.fill(x + 1, top + 1, x + 1, 14, "g" if lit else "s")
        if lit:
            p.set(x + 1, 14, "G")
    return p


SPEAKER_16 = grid("""
........kk
.......kwk
......kwdk
.kkkkkwddk
.kwwwkdddk
.kwssksddk
.kwssksddk
.kdddkdddk
.kkkkkkddk
......kkdk
.......kkk
........kk
""")

# Each wave white on its inner side and black on its outer, so it reads on light and dark bars.
WAVES_16 = [
    grid("""
k.
wk
wk
wk
wk
k.
"""),
    grid("""
k..
wk.
.wk
.wk
.wk
.wk
wk.
k..
"""),
    grid("""
kk..
wwk.
..wk
..wk
..wk
..wk
..wk
..wk
wwk.
kk..
"""),
]


def volume_16(n):
    p = at(SPEAKER_16, 16, -1, 2)
    spots = [(9, 5), (10, 4), (11, 3)]
    for i in range(n):
        x, y = spots[i]
        p.put(WAVES_16[i], x, y)
    return p


BLUETOOTH_16 = grid("""
...kkkkkk...
..knnnnnnk..
.knnnnbnnnk.
.knnnnbbnnk.
.knnbnbnbnk.
.knnnbbbnnk.
.knnnnbnnnk.
.knnnbbbnnk.
.knnbnbnbnk.
.knnnnbbnnk.
.knnnnbnnnk.
..knnnnnnk..
...kkkkkk...
""")


def bluetooth_16(on):
    rune = {"b": "w"} if on else {"n": "d", "b": "s"}
    return at(BLUETOOTH_16, 16, 2, 1, rune)


BATTERY_16 = grid("""
kkkkkkkkkkkkk..
kwwwwwwwwwwwkkk
kw.........dkdk
kw.........dkdk
kw.........dkdk
kw.........dkdk
kdddddddddddkkk
kkkkkkkkkkkkk..
""")


def battery_16(level, ink="g"):
    """`level` of 4 filled; `ink` the charge's colour."""
    p = at(BATTERY_16, 16, 0, 4)
    cols = {0: 0, 1: 2, 2: 4, 3: 7, 4: 9}[level]
    p.fill(2, 6, 10, 9, "s")
    if cols:
        p.fill(2, 6, 1 + cols, 9, ink)
        p.fill(2, 9, 1 + cols, 9, {"g": "G", "y": "o", "r": "m"}[ink])
    return p


PLUG_16 = grid("""
...k..k.........
...k..k.........
...k..k.........
.kkkkkkkk.......
.kwwwwwwdk......
.kwsssssdk......
.kwsssssdk......
..kwsssdk.......
...kwsdk........
....kdk.........
....kdk.........
....kk..........
.....k..........
.....k......kk..
......kk...k..k.
........kkk....k
""")

PHONE_16 = grid("""
..k.......
..k.......
..k.......
.kkkkkkk..
.kwwwwwdk.
.kweeeedk.
.kweeeedk.
.kwkkkkdk.
.kwswswdk.
.kwkkkkdk.
.kwswswdk.
.kwswswdk.
.kwswswdk.
.kddddddk.
..kkkkkk..
""")

PRINTER_16 = grid("""
....kkkkkkk.....
....kwwwwwk.....
....kwkkkwk.....
....kwwwwwk.....
.kkkkkkkkkkkkk..
kwwwwwwwwwwwwdk.
kwssssssssssgdk.
kwssssssssssssdk
kdddddddddddddk.
kkkkkkkkkkkkkk..
..kwwwwwwwwk....
..kwkkkkkkwk....
..kwwwwwwwwk....
..kkkkkkkkkk....
""")

UPDATE_16 = grid("""
.....kkkkk......
.....kgggk......
.....kgggk......
.....kgGGk......
..kkkkgGGkkkk...
..kgggggGGGGk...
...kgggGGGGk....
....kgGGGGk.....
.....kgGGk......
......kGk.......
.......k........
kkkkkkkkkkkkkkkk
kwwwwwwwwwwwwwdk
kwsssssssssssddk
kddddddddddddddk
kkkkkkkkkkkkkkkk
""")

RESTART_16 = grid("""
.....kkkk.k...
...kkbbbbkbk..
..kbbbbbbbbbk.
.kbbnkkkkbbk..
.kbnk....kk...
kbnk..........
kbnk......kkkk
kbnk......kbnk
kbnk......kbnk
.kbnk....kbnk.
.kbbnkkkknnbk.
..kbbnnnnnbk..
...kkbbbbkk...
.....kkkk.....
""")

KEY_16 = grid("""
..kkkk..........
.kyyyyk.........
kyykkyok........
kyk..kok........
kyykkyok........
kyyyyyokkkkkkkk.
.kyyyooyyyyyyyok
..kkkkoooooooook
.........kok.kok
.........kok..k.
..........k.....
""")

USB_16 = grid("""
......kkkkkk....
......kwwwwk....
......kwkkwk....
......kwkkwk....
......kwwwwk....
.....kkkkkkkk...
.....knbbbbnk...
.....knbbbbnk...
.....knbbbbnk...
.....knbbbbnk...
.....knbbbbnk...
.....knbbbbnk...
.....knnnnnnk...
......kkkkkk....
""")

KEYCAP_16 = grid("""
kkkkk
kwwdk
kwsdk
kwsdk
kwsdk
kdddk
kkkkk
""")

KEYCAP_HELD_16 = grid("""
kkkkk
kddwk
kdnwk
kdnwk
kdnwk
kwwwk
kkkkk
""")

# One key for SlowKeys and BounceKeys, under the clock badge.
KEYCAP_ONE_16 = grid("""
kkkkkkkkkkkk
kwwwwwwwwwdk
kwssssssssdk
kwssssssssdk
kwssssssssdk
kwssssssssdk
kwssssssssdk
kwssssssssdk
kwssssssssdk
kwssssssssdk
kddddddddddk
kkkkkkkkkkkk
""")

SHIFT_16 = grid("""
kkkkkkkkkkkkkkk
kwwwwwwwwwwwwdk
kwsssssssssssdk
kwsssssssssssdk
kwsssssssssssdk
kdddddddddddddk
kkkkkkkkkkkkkkk
""")

SHIFT_HELD_16 = grid("""
kkkkkkkkkkkkkkk
kdddddddddddddk
kdnnnnnnnnnnnwk
kdnnnnnnnnnnnwk
kdnnnnnnnnnnnwk
kwwwwwwwwwwwwwk
kkkkkkkkkkkkkkk
""")

# Shift on top, Ctrl, Alt and Super below it.
KEY_SPOTS_16 = [(0, 1), (0, 8), (5, 8), (10, 8)]


def sticky_16():
    p = at(SHIFT_16, 16, *KEY_SPOTS_16[0])
    for x, y in KEY_SPOTS_16[1:]:
        p.put(KEYCAP_16, x, y)
    return p


def sticky_held_16(i):
    x, y = KEY_SPOTS_16[i]
    return at(SHIFT_HELD_16 if i == 0 else KEYCAP_HELD_16, 16, x, y)


MOUSE_16 = grid("""
.......k........
.......k........
......k.........
...kkkkkkkk.....
..kwwwkwwwdk....
..kwssklsddk....
..kwssksssdk....
..kkkkkkkkkk....
..kwssssssdk....
..kwssssssdk....
..kwssssssdk....
..kwssssssdk....
...kwssssdk.....
....kddddk......
.....kkkk.......
""")

# Each button's pixels: (x0, y0, x1, y1) inclusive, inside its outline.
MOUSE_BUTTONS_16 = {"left": (3, 4, 5, 6), "middle": (6, 4, 7, 6), "right": (8, 4, 10, 6)}


def mouse_button_16(button, held):
    x0, y0, x1, y1 = MOUSE_BUTTONS_16[button]
    p = Pic(16)
    p.fill(x0, y0 + 1, x1, y1, "n" if held else "a")
    p.fill(x0, y0, x1, y0, "n" if held else "w")
    return p


SUN_16 = grid("""
.......o........
.......o........
..o....o....o...
...o.......o....
.....kkkkk......
....kwyyyok.....
....kyyyyok.....
ooo.kyyyyok.ooo.
....kyyyyok.....
....kyoooook....
.....kkkkk......
...o.......o....
..o....o....o...
.......o........
.......o........
""")


def sun_16(warm):
    return at(SUN_16, 16, 0, 0, {"y": "O", "w": "y", "o": "r"} if warm else None)


BELL_16 = grid("""
.......kk.......
......kwyk......
.....kwyyok.....
....kwyyyyok....
....kwyyyyok....
....kwyyyyok....
...kwyyyyyyok...
...kwyyyyyyok...
..kwyyyyyyyyok..
..kkkkkkkkkkkk..
.......kkk......
.......kk.......
""")

RECORD_16 = grid("""
....kkkk....
..kkrrrrkk..
.krwwrrrrmk.
.krwrrrrrmk.
krrrrrrrrrmk
krrrrrrrrrmk
krrrrrrrrrmk
krrrrrrrrrmk
.krrrrrrrmk.
.kmrrrrrmmk.
..kkmmmmkk..
....kkkk....
""")

STOP_16 = grid("""
wwww
wwww
wwww
wwww
""")

MIC_16 = grid("""
......kkkk......
.....kwsssk.....
.....kwkdsk.....
.....kwsssk.....
.....kwkdsk.....
.....kwsssk.....
.....kwkdsk.....
...k.kwsssk.k...
...k.kddddk.k...
...kk.kkkk.kk...
....kk....kk....
......kkkk......
.......kk.......
.......kk.......
....kkkkkkkk....
....kddddddk....
""")

CAMERA_16 = grid("""
.....kkkkkk.....
...kkwwwwssk....
..kwwsssssssk...
..kwskkkkssdk...
.kwsknnnbkssdk..
.kwsknbnnksddk..
.kwsknnnnksddk..
.kwsskkkkssddk..
..kwsssssssdk...
..kssssssssdk...
...kkddddddk....
.....kkkkk......
.......kk.......
.....kkkkkk.....
....kddddddk....
....kkkkkkkk....
""")

PIN_16 = grid("""
...kkkkk...
.kkwwrrrkk.
.kwrrrrrrmk
kwrrkkkrrmk
krrkwwwkrmk
krrkwwskrmk
krrkwsskrmk
krrrkkkrrmk
.krrrrrrmk.
.kmrrrrmmk.
..kmrrrmk..
...kmrmk...
....kmk....
.....k.....
""")

# --- badges, 16 px: a 7x7 or 8x8 picture in the bottom-right corner --------------------------

BADGE_ERROR_16 = grid("""
.kkkkk.
krrrrrk
krwrwrk
krrwrrk
krwrwrk
krrrrrk
.kkkkk.
""")

BADGE_CHECK_16 = grid("""
......kk
.....kgk
.k..kgk.
kgk.kgk.
kggkgk..
.kgggk..
..kgk...
...k....
""")

BADGE_URGENT_16 = grid("""
.kkkkk.
krrwrrk
krrwrrk
krrwrrk
krrrrrk
krrwrrk
.kkkkk.
""")

BADGE_BUSY_16 = grid("""
kkkkkkk
.kwwwk.
..kyk..
...k...
..kwk..
.kyyyk.
kkkkkkk
""")

BADGE_CLOCK_16 = grid("""
..kkkk..
.kwwwwk.
kwwkwwsk
kwwkwwsk
kwwkkksk
kwwwwwsk
.kssssk.
..kkkk..
""")

BADGE_MUTE_16 = grid("""
..kkkk..
.krrrrk.
krk..rrk
kr..rkrk
krk.r.rk
krrr.krk
.krrrrk.
..kkkk..
""")

BADGE_LIMITED_16 = grid("""
...kk...
...kk...
..kyyk..
..kykyk.
.kyykyyk
.kyyyyyk
kyyykyyk
kkkkkkkk
""")

BADGE_LOCK_16 = grid("""
..kkk..
.kdsdk.
.kd.dk.
kkkkkkk
kwyyyok
kyykyok
kyykyok
kkkkkkk
""")

BADGE_BOLT_16 = grid("""
....kkk
...kyyk
..kyyk.
.kyyykk
kkkyyyk
..kyyk.
.kyk...
.kk....
""")

BADGE_MOON_16 = grid("""
.kkkkk.
knyynnk
kyynnnk
kyynnnk
kyyynnk
knyyynk
.kkkkk.
""")

BADGE_REC_16 = grid("""
.kkkkk.
krwrrrk
krrrrmk
krrrrmk
krrrrmk
krmmmmk
.kkkkk.
""")

# Digits on a 3x5 grid: rows top to bottom, bit 2 the left column.
DIGITS = {
    "0": [7, 5, 5, 5, 7], "1": [2, 6, 2, 2, 7], "2": [7, 1, 7, 4, 7], "3": [7, 1, 7, 1, 7],
    "4": [5, 5, 7, 1, 1], "5": [7, 4, 7, 1, 7], "6": [7, 4, 7, 5, 7], "7": [7, 1, 2, 2, 2],
    "8": [7, 5, 7, 5, 7], "9": [7, 5, 7, 1, 7], "+": [0, 2, 7, 2, 0],
}


def badge_count_16(text):
    w = 4 * len(text) + 3
    p = Pic(16)
    x0, y0 = 16 - w, 16 - 9
    p.fill(x0 + 1, y0, 15 - 1, y0, "k")
    p.fill(x0 + 1, 15, 15 - 1, 15, "k")
    p.fill(x0, y0 + 1, x0, 14, "k")
    p.fill(15, y0 + 1, 15, 14, "k")
    p.fill(x0 + 1, y0 + 1, 14, 14, "r")
    for k, ch in enumerate(text):
        for row, bits in enumerate(DIGITS[ch]):
            for col in range(3):
                if bits & (4 >> col):
                    p.set(x0 + 2 + 4 * k + col, y0 + 2 + row, "w")
    return p


def corner_16(rows):
    h, w = len(rows), len(rows[0])
    return at(rows, 16, 16 - w, 16 - h)


def record_16():
    return at(RECORD_16, 16, 2, 2).put(STOP_16, 6, 6)


PICTURES_16 = {
    "net-wired": net_wired_16,
    **{f"net-wireless-{n}": (lambda n=n: wireless_16(n)) for n in range(5)},
    **{f"volume-{n}": (lambda n=n: volume_16(n)) for n in range(4)},
    "bluetooth-on": lambda: bluetooth_16(True),
    "bluetooth-off": lambda: bluetooth_16(False),
    **{f"battery-{n}": (lambda n=n: battery_16(n)) for n in range(5)},
    "battery-low": lambda: battery_16(1, "y"),
    "battery-critical": lambda: battery_16(1, "r"),
    "power-ac": lambda: at(PLUG_16, 16),
    "phone": lambda: at(PHONE_16, 16, 3, 1),
    "printer": lambda: at(PRINTER_16, 16, 0, 1),
    "update": lambda: at(UPDATE_16, 16),
    "restart": lambda: at(RESTART_16, 16, 0, 1),
    "log-off": lambda: at(KEY_16, 16, 0, 3),
    "usb-stick": lambda: at(USB_16, 16, 0, 1),
    "sticky": sticky_16,
    **{f"sticky-{k}": (lambda i=i: sticky_held_16(i)) for i, k in enumerate(["shift", "ctrl", "alt", "super"])},
    "mouse": lambda: at(MOUSE_16, 16, 1, 1),
    "key": lambda: at(KEYCAP_ONE_16, 16, 1, 1),
    **{
        f"mouse-{b}-{s}": (lambda b=b, s=s: mouse_button_16(b, s == "held"))
        for b in MOUSE_BUTTONS_16
        for s in ("picked", "held")
    },
    "sun": lambda: sun_16(False),
    "sun-warm": lambda: sun_16(True),
    "bell": lambda: at(BELL_16, 16, 0, 2),
    "recording": record_16,
    "screen": lambda: at(MONITOR_16, 16, 3, 3),
    "microphone": lambda: at(MIC_16, 16),
    "camera": lambda: at(CAMERA_16, 16),
    "location": lambda: at(PIN_16, 16, 2, 1),
    "badge-error": lambda: corner_16(BADGE_ERROR_16),
    "badge-check": lambda: corner_16(BADGE_CHECK_16),
    "badge-urgent": lambda: corner_16(BADGE_URGENT_16),
    "badge-busy": lambda: corner_16(BADGE_BUSY_16),
    "badge-mute": lambda: corner_16(BADGE_MUTE_16),
    "badge-limited": lambda: corner_16(BADGE_LIMITED_16),
    "badge-lock": lambda: corner_16(BADGE_LOCK_16),
    "badge-bolt": lambda: corner_16(BADGE_BOLT_16),
    "badge-moon": lambda: corner_16(BADGE_MOON_16),
    "badge-rec": lambda: corner_16(BADGE_REC_16),
    "badge-clock": lambda: corner_16(BADGE_CLOCK_16),
    **{f"badge-count-{n}": (lambda n=n: badge_count_16(str(n))) for n in range(1, 10)},
    "badge-count-many": lambda: badge_count_16("9+"),
}

# --- 20 px and up: shapes on a 32-unit grid ------------------------------------------------
#
# Above 16 px a picture is drawn from shapes laid out on a 32-unit grid, each pixel taken
# whole by its centre, so the edges stay hard. A body gets the light rule of the 3D chrome:
# a black outline, its inner edge facing up or left in `light`, facing down or right in
# `shadow`.


class Draw(Pic):
    def __init__(self, px):
        super().__init__(px)
        self.k = px / 32

    def centres(self):
        for y in range(self.px):
            for x in range(self.px):
                yield x, y, (x + 0.5) / self.k, (y + 0.5) / self.k

    def snap(self, v):
        return math.floor(v * self.k + 1e-6)

    # Masks: sets of pixels.
    def rect(self, x0, y0, x1, y1):
        return {(x, y) for x, y, u, v in self.centres() if x0 <= u < x1 and y0 <= v < y1}

    def rrect(self, x0, y0, x1, y1, r):
        def inside(u, v):
            cx = min(max(u, x0 + r), x1 - r)
            cy = min(max(v, y0 + r), y1 - r)
            return x0 <= u < x1 and y0 <= v < y1 and (u - cx) ** 2 + (v - cy) ** 2 <= r * r
        return {(x, y) for x, y, u, v in self.centres() if inside(u, v)}

    def ellipse(self, cx, cy, rx, ry=None):
        ry = rx if ry is None else ry
        return {(x, y) for x, y, u, v in self.centres() if ((u - cx) / rx) ** 2 + ((v - cy) / ry) ** 2 <= 1}

    def ring(self, cx, cy, r0, r1, a0=None, a1=None):
        """Between radii r0 and r1; with a0, a1 only from angle a0 to a1 (degrees, 0 right, clockwise)."""
        def inside(u, v):
            d = math.hypot(u - cx, v - cy)
            if not r0 <= d <= r1:
                return False
            if a0 is None:
                return True
            a = math.degrees(math.atan2(v - cy, u - cx))
            return (a - a0) % 360 <= (a1 - a0) % 360
        return {(x, y) for x, y, u, v in self.centres() if inside(u, v)}

    def poly(self, pts):
        def inside(u, v):
            n, hit = len(pts), False
            for i in range(n):
                (x0, y0), (x1, y1) = pts[i], pts[(i + 1) % n]
                if (y0 > v) != (y1 > v) and u < x0 + (v - y0) * (x1 - x0) / (y1 - y0):
                    hit = not hit
            return hit
        return {(x, y) for x, y, u, v in self.centres() if inside(u, v)}

    def stroke(self, pts, width):
        """A polyline `width` units wide."""
        def dist(u, v, a, b):
            (x0, y0), (x1, y1) = a, b
            dx, dy = x1 - x0, y1 - y0
            t = 0 if dx == dy == 0 else max(0, min(1, ((u - x0) * dx + (v - y0) * dy) / (dx * dx + dy * dy)))
            return math.hypot(u - x0 - t * dx, v - y0 - t * dy)
        half = width / 2
        return {
            (x, y) for x, y, u, v in self.centres()
            if any(dist(u, v, pts[i], pts[i + 1]) <= half for i in range(len(pts) - 1))
        }

    def line(self, pts):
        """A one-pixel polyline through snapped points."""
        out = set()
        for (a, b), (c, e) in zip(pts, pts[1:]):
            x0, y0, x1, y1 = self.snap(a), self.snap(b), self.snap(c), self.snap(e)
            n = max(abs(x1 - x0), abs(y1 - y0), 1)
            for i in range(n + 1):
                out.add((round(x0 + (x1 - x0) * i / n), round(y0 + (y1 - y0) * i / n)))
        return out

    def dot(self, x, y):
        return {(self.snap(x), self.snap(y))}

    # Painting.
    def paint(self, mask, ch):
        for x, y in mask:
            if 0 <= x < self.px and 0 <= y < self.px:
                self.cells[y][x] = ch
        return self

    def body(self, mask, face, light=None, shadow=None, outline="k"):
        edge = {(x, y) for x, y in mask if any(n not in mask for n in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)))}
        if outline is None:
            edge = set()
        inner = mask - edge
        for x, y in mask:
            if (x, y) in edge:
                ch = outline
            elif light and ((x, y - 1) not in inner or (x - 1, y) not in inner):
                ch = light
            elif shadow and ((x, y + 1) not in inner or (x + 1, y) not in inner):
                ch = shadow
            else:
                ch = face
            if ch and 0 <= x < self.px and 0 <= y < self.px:
                self.cells[y][x] = ch
        return self

    def sunken(self, mask, face, dark="d", lit="w"):
        """A recess: its edge dark where it faces up or left, lit where it faces down or right."""
        edge = {(x, y) for x, y in mask if any(n not in mask for n in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)))}
        for x, y in mask:
            if (x, y) in edge:
                ch = dark if ((x, y - 1) not in mask or (x - 1, y) not in mask) else lit
            else:
                ch = face
            self.cells[y][x] = ch
        return self


SILVER_BODY = dict(face="s", light="w", shadow="d")


def monitor(d, x, y, w, h):
    """A monitor `w` x `h` units with its stand below, top-left at (x, y)."""
    d.body(d.rect(x, y, x + w, y + h), **SILVER_BODY)
    d.sunken(d.rect(x + 2, y + 2, x + w - 2, y + h - 4), "t")
    d.paint(d.line([(x + 4, y + 4), (x + 6, y + 4)]) | d.dot(x + 4, y + 5), "c")
    d.paint(d.rect(x + w - 5, y + h - 3, x + w - 3, y + h - 2), "g")
    mid = x + w / 2
    d.body(d.rect(mid - 2, y + h - 1, mid + 2, y + h + 2), **SILVER_BODY)
    d.body(d.rect(x + 3, y + h + 1, x + w - 3, y + h + 4), **SILVER_BODY)


def net_wired(d):
    monitor(d, 0, 0, 18, 13)
    d.paint(d.line([(9, 17), (9, 22), (13, 22)]), "k")
    monitor(d, 13, 14, 18, 13)


def wireless(n):
    def draw(d):
        for i in range(4):
            x, top = 1 + 8 * i, 22 - 6 * i
            m = d.rect(x, top, x + 6, 31)
            if i < n:
                d.body(m, "g", shadow="G")
            else:
                d.body(m, **SILVER_BODY)
    return draw


def volume(n):
    def draw(d):
        d.body(d.rect(2, 11, 9, 21), **SILVER_BODY)
        d.body(d.poly([(8, 11), (16, 3), (16, 29), (8, 21)]), "d", light="s", shadow="k")
        for i in range(n):
            r = 6 + 5 * i
            d.paint(d.ring(14, 16, r - 1, r, -50, 50), "w")
            d.paint(d.ring(14, 16, r, r + 1.2, -50, 50), "k")
    return draw


def bluetooth(on):
    def draw(d):
        if on:
            d.body(d.ellipse(16, 16, 10, 14.5), "n", light="b", shadow="n")
        else:
            d.body(d.ellipse(16, 16, 10, 14.5), **SILVER_BODY)
        rune = [(11, 10.5), (21, 21.5), (16, 26.5), (16, 5.5), (21, 10.5), (11, 21.5)]
        d.paint(d.stroke(rune, 2), "w" if on else "d")
    return draw


def battery(level, ink="g"):
    deep = {"g": "G", "y": "o", "r": "m"}[ink]
    def draw(d):
        d.body(d.rect(28, 13, 31, 20), **SILVER_BODY)
        d.body(d.rect(1, 8, 29, 25), **SILVER_BODY)
        d.sunken(d.rect(3, 10, 27, 23), "s")
        cols = [0, 4, 10, 16, 22][level]
        if cols:
            d.body(d.rect(4, 11, 4 + cols, 22), ink, light="w", shadow=deep, outline=None)
    return draw


def power_ac(d):
    d.body(d.rect(10, 1, 13, 9), **SILVER_BODY)
    d.body(d.rect(19, 1, 22, 9), **SILVER_BODY)
    d.body(d.rect(6, 8, 26, 16) | d.poly([(7, 15), (25, 15), (20, 22), (12, 22)]), **SILVER_BODY)
    d.body(d.rect(13, 21, 19, 25), "d", light="s", shadow="k")
    cord = [(16, 24), (16, 28), (18, 30.5), (23, 30.5), (25, 28.5), (28, 27.5), (31, 28.5)]
    d.paint(d.stroke(cord, 2.5), "k")


def phone(d):
    d.body(d.rect(11, 0, 14, 8), "d", light="s", shadow="k")
    d.body(d.rrect(9, 5, 23, 31, 2), **SILVER_BODY)
    d.sunken(d.rect(11, 8, 21, 15), "e")
    d.paint(d.line([(13, 10), (18, 10)]) | d.line([(13, 12), (16, 12)]), "G")
    for row in range(4):
        for col in range(3):
            x, y = 11 + 3.5 * col, 17 + 3.3 * row
            if d.px >= 32:
                d.body(d.rect(x, y, x + 3, y + 2.5), "w", outline="k")
            else:
                d.paint(d.dot(x + 1, y + 1), "k")


def printer(d):
    d.body(d.rect(8, 1, 24, 13), "w", shadow="s")
    d.paint(d.line([(11, 4), (21, 4)]) | d.line([(11, 6), (19, 6)]) | d.line([(11, 8), (21, 8)]), "d")
    d.body(d.rect(1, 11, 31, 25), **SILVER_BODY)
    d.paint(d.line([(3, 16), (28, 16)]), "d")
    d.paint(d.rect(25, 13, 28, 15), "g")
    d.body(d.rect(6, 20, 26, 31), "w", shadow="s")
    d.paint(d.line([(9, 25), (23, 25)]) | d.line([(9, 27), (19, 27)]), "d")
    d.paint(d.line([(4, 20), (27, 20)]), "k")


def update(d):
    d.body(d.poly([(11, 1), (21, 1), (21, 11), (28, 11), (16, 23), (4, 11), (11, 11)]), "g", light="w", shadow="G")
    d.body(d.rect(1, 22, 31, 31), **SILVER_BODY)
    d.sunken(d.rect(4, 24, 28, 27), "k")


def restart(d):
    d.body(d.ring(16, 17, 8, 13.5, -60, 270), "b", light="a", shadow="n")
    d.body(d.poly([(15, 0), (24, 7), (15, 14)]), "b", light="a", shadow="n")


def log_off(d):
    bow = d.ellipse(9, 14, 8) - d.ellipse(7.5, 12.5, 2.6)
    shaft = d.rect(15, 11, 31, 17) | d.rect(21, 16, 24, 22) | d.rect(26, 16, 29, 20)
    d.body(bow | shaft, "y", light="w", shadow="o")


def usb_stick(d):
    d.body(d.rect(10, 0, 22, 11), **SILVER_BODY)
    d.paint(d.rect(13, 3, 15, 6) | d.rect(17, 3, 19, 6), "k")
    d.body(d.rrect(8, 10, 24, 31, 2), "b", light="a", shadow="n")
    d.sunken(d.rect(11, 15, 21, 26), "w", dark="n", lit="a")


KEYS_32 = [(1, 2, 31, 15), (1, 17, 10, 30), (11, 17, 21, 30), (22, 17, 31, 30)]


def keycap(d, i, held):
    x0, y0, x1, y1 = KEYS_32[i]
    m = d.rect(x0, y0, x1, y1)
    if held:
        d.body(m, "n", light="d", shadow="w")
    else:
        d.body(m, **SILVER_BODY)
    ink = "w" if held else "k"
    if d.px < 32:
        return
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    if i == 0:
        cx = x0 + 7
        d.paint(d.line([(cx - 4, cy), (cx, cy - 4), (cx + 4, cy), (cx + 2, cy), (cx + 2, cy + 3), (cx - 2, cy + 3), (cx - 2, cy), (cx - 4, cy)]), ink)
    elif i == 1:
        d.paint(d.line([(cx - 3, cy + 1.5), (cx, cy - 1.5), (cx + 3, cy + 1.5)]), ink)
    elif i == 2:
        d.paint(d.line([(cx - 3.5, cy - 2), (cx - 1, cy - 2), (cx + 1.5, cy + 2), (cx + 3.5, cy + 2)]) | d.line([(cx + 1, cy - 2), (cx + 3.5, cy - 2)]), ink)
    else:
        d.paint(d.line([(cx, cy - 3), (cx + 3, cy), (cx, cy + 3), (cx - 3, cy), (cx, cy - 3)]), ink)


def sticky(d):
    for i in range(4):
        keycap(d, i, False)


def sticky_held(i):
    return lambda d: keycap(d, i, True)


def key(d):
    d.body(d.rect(1, 1, 25, 25), **SILVER_BODY)


MOUSE_SHAPE = (7, 7, 25, 31, 8)
MOUSE_BUTTONS = {"left": (7, 7, 13, 16), "middle": (13, 7, 19, 16), "right": (19, 7, 25, 16)}


def mouse(d):
    d.paint(d.line([(16, 7), (16, 4), (18, 2), (22, 1)]), "k")
    d.body(d.rrect(*MOUSE_SHAPE), **SILVER_BODY)
    d.paint(d.line([(7, 16), (25, 16)]) | d.line([(13, 7), (13, 16)]) | d.line([(19, 7), (19, 16)]), "k")
    d.body(d.rect(15, 9, 17, 14), "d", outline="k")


def mouse_button(button, held):
    def draw(d):
        x0, y0, x1, y1 = MOUSE_BUTTONS[button]
        shape = d.rrect(*MOUSE_SHAPE)
        inner = {(x, y) for x, y in d.rect(x0, y0, x1, y1) & shape
                 if all(n in shape for n in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)))}
        inner -= d.line([(13, 7), (13, 16)]) | d.line([(19, 7), (19, 16)]) | d.line([(7, 16), (25, 16)])
        d.paint(inner, "n" if held else "a")
        if not held:
            top = min(y for _, y in inner)
            d.paint({(x, y) for x, y in inner if y == top}, "w")
    return draw


def sun(warm):
    def draw(d):
        disc, ray = ("O", "r") if warm else ("y", "o")
        for a in range(0, 360, 45):
            t = math.radians(a)
            c, s = math.cos(t), math.sin(t)
            d.paint(d.stroke([(16 + 10.5 * c, 16 + 10.5 * s), (16 + 15 * c, 16 + 15 * s)], 2.2 if d.px >= 32 else 1.4), ray)
        d.body(d.ellipse(16, 16, 8), disc, light="w" if not warm else "y", shadow="o" if not warm else "r")
    return draw


def bell(d):
    d.body(d.rect(14, 1, 18, 5), "y", light="w", shadow="o")
    shape = d.ellipse(16, 12, 8, 8) | d.poly([(8, 12), (24, 12), (26, 23), (29, 25), (3, 25), (6, 23)])
    d.body(shape | d.rect(3, 23, 29, 27), "y", light="w", shadow="o")
    d.body(d.ellipse(16, 28.5, 3, 2.5), "o", light="y", shadow="o")


def recording(d):
    d.body(d.ellipse(16, 16, 14), "r", shadow="m")
    d.paint(d.ring(16, 16, 10.5, 11.8, 190, 260), "w")
    d.body(d.rect(11, 11, 21, 21), "w", shadow="s")


def screen(d):
    monitor(d, 2, 2, 28, 21)


def microphone(d):
    d.body(d.ring(16, 13, 7.5, 9.5, 0, 180) | d.rect(15, 21, 17, 27), **SILVER_BODY)
    d.body(d.rrect(10, 1, 22, 19, 6), **SILVER_BODY)
    for y in (6, 9, 12, 15):
        d.paint(d.line([(13, y), (19, y)]), "d")
    d.body(d.rrect(8, 26, 24, 31, 1.5), **SILVER_BODY)


def camera(d):
    d.body(d.rect(14, 23, 18, 28), "d", light="s", shadow="k")
    d.body(d.rrect(7, 26, 25, 31, 2), **SILVER_BODY)
    d.body(d.ellipse(16, 13, 12), **SILVER_BODY)
    d.body(d.ellipse(16, 13, 6.5), "n", light="b", shadow="k")
    d.paint(d.ellipse(14.5, 11.5, 1.6), "a")


def location(d):
    tip = d.poly([(9, 17), (23, 17), (16, 31)])
    d.body(d.ellipse(16, 12, 10) | tip, "r", light="w", shadow="m")
    d.body(d.ellipse(16, 12, 4), "w", shadow="s")


# Badges sit in the bottom-right 14 units.
def badge_disc(d, face="r"):
    d.body(d.ellipse(25, 25, 7), face, shadow={"r": "m", "n": "n"}[face])


def cross(d, x0, y0, x1, y1):
    """An X from (x0, y0) to (x1, y1): strokes at 32 px and up, single pixels below."""
    if d.px >= 32:
        return d.stroke([(x0, y0), (x1, y1)], 1.6) | d.stroke([(x1, y0), (x0, y1)], 1.6)
    return d.line([(x0, y0), (x1, y1)]) | d.line([(x1, y0), (x0, y1)])


def badge_error(d):
    badge_disc(d)
    d.paint(cross(d, 22, 22, 28, 28), "w")


def badge_urgent(d):
    badge_disc(d)
    d.paint(d.rect(24, 20, 26, 26) | d.rect(24, 28, 26, 30), "w")


def badge_check(d):
    d.body(d.stroke([(19, 25), (23, 29), (30, 19)], 3.6), "g", shadow="G")


def badge_busy(d):
    d.body(d.poly([(19.5, 19), (30.5, 19), (25, 25.5)]) | d.poly([(25, 24.5), (30.5, 31), (19.5, 31)]), "w")
    d.paint(d.poly([(21, 30), (29, 30), (25, 25.5)]) | d.poly([(22, 20.5), (28, 20.5), (25, 23)]), "y")
    d.body(d.rect(18, 17.5, 32, 20.5), "o", light="y")
    d.body(d.rect(18, 29.5, 32, 32.5), "o", light="y")


def badge_mute(d):
    """A red ring and slash on white, so it reads on a dark bar as on a light one."""
    d.body(d.ellipse(25, 25, 7), "r")
    face = d.ellipse(25, 25, 4.3)
    slash = [(22, 28), (28, 22)]
    d.paint(face, "w")
    d.paint(face & (d.stroke(slash, 1.9) if d.px >= 32 else d.line(slash)), "r")


def badge_limited(d):
    d.body(d.poly([(25, 17), (32, 31.5), (18, 31.5)]), "y", shadow="o")
    d.paint(d.rect(24, 22, 26, 27) | d.rect(24, 28, 26, 30), "k")


def badge_lock(d):
    d.body(d.ring(25, 23, 3, 5.2, 180, 360) | d.rect(20, 22, 22.2, 24) | d.rect(27.8, 22, 30, 24), **SILVER_BODY)
    d.body(d.rect(18, 23, 32, 32), "y", light="w", shadow="o")
    d.paint(d.rect(24, 26, 26, 30), "k")


def badge_bolt(d):
    d.body(d.poly([(23, 14.5), (16, 25), (22, 25), (19.5, 32.5), (31, 20), (25, 20), (30, 14.5)]), "y", light="w", shadow="o")


def badge_moon(d):
    badge_disc(d, "n")
    d.paint(d.ellipse(24, 25, 4.6) - d.ellipse(26.5, 23.5, 4), "y")


def badge_rec(d):
    d.body(d.ellipse(25, 25, 6.5), "r", shadow="m")
    d.paint(d.ring(25, 25, 3.6, 4.6, 190, 260), "w")


def badge_clock(d):
    d.body(d.ellipse(25, 25, 7), "w", shadow="s")
    hands = [(25, 20.5), (25, 25), (29, 25)]
    d.paint(d.stroke(hands, 1.6) if d.px >= 32 else d.line(hands), "k")


def badge_count(text):
    """A red tag in the corner with `text` in DIGITS, each digit cell `k` px: laid out in
    pixels, so the digits stay whole at every size."""
    def draw(d):
        k = 2 if d.px >= 32 else 1
        x1 = y1 = d.px
        x0 = x1 - (4 * len(text) - 1) * k - 4 * k - 2
        y0 = y1 - 5 * k - 6
        mask = {(x, y) for x in range(x0, x1) for y in range(y0, y1)}
        mask -= {(x0, y0), (x1 - 1, y0), (x0, y1 - 1), (x1 - 1, y1 - 1)}
        d.body(mask, "r", shadow="m")
        for i, ch in enumerate(text):
            for row, bits in enumerate(DIGITS[ch]):
                for col in range(3):
                    if bits & (4 >> col):
                        x = x0 + 3 + (4 * i + col) * k
                        y = y0 + 3 + row * k
                        d.paint({(x + a, y + b) for a in range(k) for b in range(k)}, "w")
    return draw


PICTURES = {
    "net-wired": net_wired,
    **{f"net-wireless-{n}": wireless(n) for n in range(5)},
    **{f"volume-{n}": volume(n) for n in range(4)},
    "bluetooth-on": bluetooth(True),
    "bluetooth-off": bluetooth(False),
    **{f"battery-{n}": battery(n) for n in range(5)},
    "battery-low": battery(1, "y"),
    "battery-critical": battery(1, "r"),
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
    "screen": screen,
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


def drawn(name, px):
    d = Draw(px)
    PICTURES[name](d)
    return d


def drawing(name, px):
    """The picture `name` drawn on a `px` grid."""
    if px == 16:
        return PICTURES_16[name]().image()
    return drawn(name, px).image()


def cell(name, size):
    src, k = SOURCE[size]
    im = drawing(name, src)
    return im.resize((size, size), Image.NEAREST) if k > 1 else im


def strip(name):
    out = Image.new("RGBA", (sum(SIZES), STRIP_H), (0, 0, 0, 0))
    x = 0
    for size in SIZES:
        out.paste(cell(name, size), (x, 0))
        x += size
    return out


def main():
    out = OUT
    if sys.argv[1:2] == ["--out"]:
        out = Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    for name in PICTURES_16:
        strip(name).save(out / f"{name}.png", optimize=True)


if __name__ == "__main__":
    main()
