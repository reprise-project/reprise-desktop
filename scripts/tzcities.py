#!/usr/bin/env python3
"""Write src/tzcity/cities.txt, the towns the automatic time zone looks up, from GeoNames'
cities15000.txt (https://download.geonames.org/export/dump/cities15000.zip, CC BY 4.0).

Usage: scripts/tzcities.py CITIES15000_TXT [ZONEINFO_DIR] > src/tzcity/cities.txt

Each line is a zone and its towns as latitude,longitude in hundredths of a degree. A town keeps
its zone when zone.tab lists it, so a country keeps its own zone where tzdata.zi links it to a
neighbour's; any other name is replaced by its link target. A zone.tab zone with no town gets its
principal city as one. A town is dropped when a bigger kept town of the same zone lies within
THIN_KM and no town of another zone lies within BORDER_KM, so only towns away from a zone's edge
are thinned.
"""
import math
import os
import sys
from collections import defaultdict

THIN_KM = 80.0
BORDER_KM = 100.0
CELL = 2.0

# GeoNames ids whose zone the source gives wrong.
OVERRIDES = {
    "4266307": "America/Indiana/Vincennes",  # Vincennes, Indiana
    "4029308": "America/Bahia_Banderas",  # San Jose del Valle, Nayarit
}


def links(path):
    out = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            p = line.split()
            if len(p) == 3 and p[0] == "L":
                out[p[2]] = p[1]
    return out


def angle(s, deg):
    d = s[1:]
    v = int(d[:deg]) + int(d[deg : deg + 2]) / 60 + (int(d[deg + 2 : deg + 4]) / 3600 if len(d) > deg + 2 else 0)
    return -v if s[0] == "-" else v


def zone_tab(path):
    out = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#"):
                continue
            c = line.rstrip("\n").split("\t")
            split = max(c[1].rfind("+"), c[1].rfind("-"))
            out[c[2]] = (round(angle(c[1][:split], 2), 2), round(angle(c[1][split:], 3), 2))
    return out


def km(a, b):
    la1, lo1, la2, lo2 = map(math.radians, (a[0], a[1], b[0], b[1]))
    h = math.sin((la2 - la1) / 2) ** 2 + math.cos(la1) * math.cos(la2) * math.sin((lo2 - lo1) / 2) ** 2
    return 2 * 6371.0 * math.asin(min(1.0, math.sqrt(h)))


def cell(at):
    return (math.floor(at[0] / CELL), math.floor(at[1] / CELL))


def around(grid, at):
    ci, cj = cell(at)
    half = int(180 / CELL)
    for di in (-1, 0, 1):
        for dj in range(-3, 4):
            yield from grid.get((ci + di, (cj + dj + half) % (2 * half) - half), ())


def main():
    zoneinfo = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/zoneinfo"
    alias = links(os.path.join(zoneinfo, "tzdata.zi"))
    cities = zone_tab(os.path.join(zoneinfo, "zone.tab"))
    towns = []
    unused = set(OVERRIDES)
    with open(sys.argv[1], encoding="utf-8") as f:
        for line in f:
            c = line.rstrip("\n").split("\t")
            if len(c) < 18 or not c[17]:
                continue
            zone = OVERRIDES.get(c[0], c[17])
            unused.discard(c[0])
            if zone not in cities:
                zone = alias.get(zone, zone)
            at = (round(float(c[4]), 2), round(float(c[5]), 2))
            towns.append((int(c[14] or 0), at, zone))
    if unused:
        sys.exit(f"tzcities: no GeoNames row for override ids {sorted(unused)}")
    zones = {zone for _, _, zone in towns}
    towns += [(0, at, zone) for zone, at in cities.items() if zone not in zones]
    towns.sort(key=lambda t: (-t[0], t[1], t[2]))

    every = defaultdict(list)
    for _, at, zone in towns:
        every[cell(at)].append((at, zone))

    kept = defaultdict(list)
    out = defaultdict(list)
    for _, at, zone in towns:
        near = lambda grid, d, same: any(
            (z == zone) == same and km(at, a) < d for a, z in around(grid, at)
        )
        if near(kept, THIN_KM, True) and not near(every, BORDER_KM, False):
            continue
        kept[cell(at)].append((at, zone))
        out[zone].append(at)

    for zone in sorted(out):
        pts = sorted(set(out[zone]))
        print(zone, " ".join(f"{round(a * 100)},{round(o * 100)}" for a, o in pts))


if __name__ == "__main__":
    main()
