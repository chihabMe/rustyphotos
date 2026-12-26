"""Packs city names and coastlines into assets/places.bin.

Sources: GeoNames cities15000 and countryInfo (CC BY 4.0, geonames.org),
Natural Earth 1:50m land and borders (public domain, naturalearthdata.com).

    python make-places.py cities15000.txt countryInfo.txt land.geojson borders.geojson places.bin
"""
import json, math, struct, sys

cities, countries, land, borders, out = sys.argv[1:]


def simplify(p, eps):
    """Douglas and Peucker: drop points that do not change the shape."""
    keep = {0, len(p) - 1}
    todo = [(0, len(p) - 1)]
    while todo:
        a, b = todo.pop()
        (ax, ay), (bx, by) = p[a], p[b]
        dx, dy = bx - ax, by - ay
        length = math.hypot(dx, dy)
        far, at = 0, None
        for i in range(a + 1, b):
            x, y = p[i][0] - ax, p[i][1] - ay
            d = abs(x * dy - y * dx) / length if length > 1e-9 else math.hypot(x, y)
            if d > far:
                far, at = d, i
        if far > eps:
            keep.add(at)
            todo += [(a, at), (at, b)]
    return [p[i] for i in sorted(keep)]


def lines(path):
    for f in json.load(open(path))["features"]:
        g = f["geometry"]
        c = g["coordinates"]
        yield from {
            "Polygon": lambda: c,
            "MultiPolygon": lambda: [r for poly in c for r in poly],
            "LineString": lambda: [c],
            "MultiLineString": lambda: c,
        }[g["type"]]()


def pack(lon, lat):
    return struct.pack("<hh", round(lon * 182), round(lat * 364))


names = []
codes = {}
for l in open(countries, encoding="utf8"):
    if not l.startswith("#"):
        f = l.split("\t")
        codes[f[0]] = len(names)
        names.append(f[4])

data = bytearray(struct.pack("<H", len(names)))
for n in names:
    b = n.encode()
    data += bytes([len(b)]) + b

rows = []
for l in open(cities, encoding="utf8"):
    f = l.rstrip("\n").split("\t")
    # Parts of a city would only make its name harder to recognise.
    if f[7] == "PPLX":
        continue
    rows.append((float(f[4]), float(f[5]), int(f[14]), f[8], f[1]))
rows.sort()
data += struct.pack("<I", len(rows))
for lat, lon, people, code, name in rows:
    b = name.encode()[:255]
    size = min(255, round(10 * math.log2(max(people, 1))))
    data += pack(lon, lat) + bytes([codes[code], size, len(b)]) + b

for path, eps in ((land, 0.04), (borders, 0.04)):
    all_lines = [simplify(l, eps) for l in lines(path)]
    all_lines = [l for l in all_lines if len(l) > 1]
    data += struct.pack("<I", len(all_lines))
    for l in all_lines:
        data += struct.pack("<I", len(l)) + b"".join(pack(*p[:2]) for p in l)
    print(path, len(all_lines), "lines,", sum(map(len, all_lines)), "points")
open(out, "wb").write(data)
print(len(rows), "cities,", len(data), "bytes")
