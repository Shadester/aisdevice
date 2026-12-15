#!/usr/bin/env python3
"""Turn an OSM coastline GeoJSON export into main/coast.c: closed land polygons for a region.

Most people want tools/region.py, which downloads the data, calls this and also writes main/region.h. Use this file directly
only to convert an export you already have.

Export (browser): https://overpass-turbo.eu  query  [out:json][timeout:90];way["natural"="coastline"](37.35,-122.75,38.05,-122.15);out geom;
then Export -> GeoJSON. Usage: tools/mkcoast.py export.geojson main/coast.c [tolerance_deg [south west north east]]
The box must match the Overpass query bbox (default 37.35 -122.75 38.05 -122.15). Writes main/coast.c and main/coast.h.

OSM rule: land is on the LEFT of a coastline way. Open chains are clipped to the region box and closed along
the box boundary counter-clockwise, so every polygon encloses land and the device can even-odd scanline fill it.
Data (c) OpenStreetMap contributors, ODbL.
"""
import json, math, sys

def stitch(ways):
    chains = [list(w) for w in ways]
    merged = True
    while merged:
        merged = False
        by_start = {}
        for i, c in enumerate(chains):
            by_start.setdefault(tuple(c[0]), []).append(i)
        for i, c in enumerate(chains):
            if tuple(c[0]) == tuple(c[-1]):
                continue
            for j in by_start.get(tuple(c[-1]), []):
                if j != i and tuple(chains[j][0]) != tuple(chains[j][-1]) or (j != i and len(chains[j]) > 1):
                    chains[i] = c + chains[j][1:]
                    del chains[j]
                    merged = True
                    break
            if merged:
                break
    return chains


def dp(pts, tol):
    if len(pts) < 3:
        return pts
    (x1, y1), (x2, y2) = pts[0], pts[-1]
    dx, dy = x2 - x1, y2 - y1
    n = math.hypot(dx, dy) or 1e-12
    d, i = max((abs(dy * (p[0] - x1) - dx * (p[1] - y1)) / n, k) for k, p in enumerate(pts[1:-1], 1))
    if d <= tol:
        return [pts[0], pts[-1]]
    return dp(pts[:i + 1], tol)[:-1] + dp(pts[i:], tol)


def simplify_ring(r, tol):
    if len(r) < 4:
        return r
    k = max(range(len(r)), key=lambda i: math.hypot(r[i][0] - r[0][0], r[i][1] - r[0][1]))
    return dp(r[:k + 1], tol)[:-1] + dp(r[k:] + [r[0]], tol)[:-1]


def pip(rings, lat, lon):
    n = False
    for r in rings:
        for (x0, y0), (x1, y1) in zip(r, r[1:] + r[:1]):
            if (y0 > lat) != (y1 > lat) and lon < x0 + (lat - y0) * (x1 - x0) / (y1 - y0):
                n = not n
    return n


# lat, lon, is_land   (sanity check of the whole pipeline, incl. the land-on-the-left assumption; points outside the box are skipped)
CHECKS = [(37.8044, -122.2712, True), (37.8715, -122.2730, True), (37.7880, -122.4075, True), (37.860, -122.430, True),
          (37.8190, -122.4786, False), (37.700, -122.600, False), (37.850, -122.400, False), (37.900, -122.430, False),
          (38.2300, -122.6400, True), (37.4500, -122.6500, False), (38.3000, -122.2900, True)]  # Petaluma, off Half Moon Bay, Napa


def ways_from_geojson(features):
    """GeoJSON export from Overpass Turbo -> list of coordinate lists ((lon, lat) tuples)."""
    ways = []
    for f in features:
        g = f["geometry"]
        if g["type"] == "LineString":
            ways.append([tuple(p) for p in g["coordinates"]])
        elif g["type"] == "Polygon":
            ways.append([tuple(p) for p in g["coordinates"][0]])
    return ways


class Box:
    """The region box (south, west, north, east in degrees): clips coastline chains to it and closes them into land polygons."""

    def __init__(self, south, west, north, east):
        self.lat0, self.lon0, self.lat1, self.lon1 = south, west, north, east
        self.w, self.h = east - west, north - south
        self.p = 2 * (self.w + self.h)  # perimeter, the boundary is walked counter-clockwise from the south-west corner
        self.corners = [(0.0, (west, south)), (self.w, (east, south)), (self.w + self.h, (east, north)), (2 * self.w + self.h, (west, north))]

    def clip_seg(self, p, q):
        """Liang-Barsky against the region. Returns (a, b) clipped points or None. Boundary hits are set exactly."""
        (x0, y0), (x1, y1) = p, q
        dx, dy = x1 - x0, y1 - y0
        t0, t1 = 0.0, 1.0
        for pp, qq in ((-dx, x0 - self.lon0), (dx, self.lon1 - x0), (-dy, y0 - self.lat0), (dy, self.lat1 - y0)):
            if pp == 0:
                if qq < 0:
                    return None
                continue
            r = qq / pp
            if pp < 0:
                if r > t1: return None
                t0 = max(t0, r)
            else:
                if r < t0: return None
                t1 = min(t1, r)
        a = (x0 + t0 * dx, y0 + t0 * dy)
        b = (x0 + t1 * dx, y0 + t1 * dy)
        snap = lambda v, lo, hi: lo if abs(v - lo) < 1e-12 else hi if abs(v - hi) < 1e-12 else v
        return ((snap(a[0], self.lon0, self.lon1), snap(a[1], self.lat0, self.lat1)), (snap(b[0], self.lon0, self.lon1), snap(b[1], self.lat0, self.lat1)))

    def inside(self, p):
        return self.lon0 <= p[0] <= self.lon1 and self.lat0 <= p[1] <= self.lat1

    def clip_chain(self, pts):
        """Returns (pieces, whole). pieces: open polylines starting/ending on the box edge. whole: chain fully inside."""
        if all(self.inside(p) for p in pts):
            return [], pts
        k = next(i for i, p in enumerate(pts) if not self.inside(p))   # rotate so we start outside (rings)
        if tuple(pts[0]) == tuple(pts[-1]):
            pts = pts[k:-1] + pts[:k + 1]
        pieces, cur = [], []
        for p, q in zip(pts, pts[1:]):
            s = self.clip_seg(p, q)
            if not s:
                continue
            a, b = s
            if not cur:
                cur = [a]
            cur.append(b)
            if b != tuple(q) and b != q:   # exited the box
                pieces.append(cur)
                cur = []
        if cur:
            pieces.append(cur)
        return [pc for pc in pieces if len(pc) > 1], None

    def tpos(self, p):
        x, y = p
        if y == self.lat0: return x - self.lon0
        if x == self.lon1: return self.w + (y - self.lat0)
        if y == self.lat1: return self.w + self.h + (self.lon1 - x)
        if x == self.lon0: return 2 * self.w + self.h + (self.lat1 - y)
        raise ValueError("point not on boundary %r" % (p,))

    def close_pieces(self, pieces):
        rings, used = [], [False] * len(pieces)
        starts = sorted((self.tpos(pc[0]), i) for i, pc in enumerate(pieces))
        for first in range(len(pieces)):
            if used[first]:
                continue
            ring, i = [], first
            while not used[i]:
                used[i] = True
                ring += pieces[i]
                te = self.tpos(pieces[i][-1])
                # next entry counter-clockwise from the exit
                d, j = min(((ts - te) % self.p, j) for ts, j in starts)
                for ct, cp in sorted(self.corners, key=lambda c: (c[0] - te) % self.p):
                    if 0 < (ct - te) % self.p < d:
                        ring.append(cp)
                i = j
            rings.append(ring)
        return rings

    def build_rings(self, ways, tol):
        """Coastline ways -> closed land polygons clipped to the box (lon, lat tuples, implicitly closed)."""
        pieces, rings = [], []
        for c in stitch(ways):
            pcs, whole = self.clip_chain(c)
            pieces += pcs
            if whole is not None:
                if tuple(whole[0]) == tuple(whole[-1]):
                    rings.append(whole[:-1])
                else:
                    print("warning: open chain inside the box, dropped (%d pts)" % len(whole))
        pieces = [dp(p, tol) for p in pieces]
        rings = [simplify_ring(r, tol) for r in rings]
        return [r for r in rings if len(r) >= 3] + [simplify_ring(r, tol) for r in self.close_pieces(pieces)]

    def selftest_generic(self, ways, rings, samples=150, offset_m=60):
        """Needs no knowledge of the place: 60 m to the left of an OSM coastline segment must be land and 60 m to the right
        water (closed island ways: the two sides must differ). Returns (passed, tested)."""
        import random
        rnd = random.Random(1)
        m_lat = 111320.0
        cos = math.cos(math.radians((self.lat0 + self.lat1) / 2))
        cand = []
        for w in ways:
            closed = tuple(w[0]) == tuple(w[-1])
            for p, q in zip(w, w[1:]):
                dx, dy = (q[0] - p[0]) * cos * m_lat, (q[1] - p[1]) * m_lat
                length = math.hypot(dx, dy)
                mx, my = (p[0] + q[0]) / 2, (p[1] + q[1]) / 2
                if length > 100 and self.lon0 + 0.01 < mx < self.lon1 - 0.01 and self.lat0 + 0.01 < my < self.lat1 - 0.01:
                    cand.append((mx, my, -dy / length, dx / length, closed))
        rnd.shuffle(cand)
        ok = n = 0
        for mx, my, nx, ny, closed in cand[:samples]:
            dlon, dlat = nx * offset_m / (m_lat * cos), ny * offset_m / m_lat
            left, right = pip(rings, my + dlat, mx + dlon), pip(rings, my - dlat, mx - dlon)
            n += 1
            ok += (left != right) if closed else (left and not right)
        return ok, n

    def write_outputs(self, rings, out_c, out_h, source="OpenStreetMap coastline (ODbL, (c) OpenStreetMap contributors)"):
        with open(out_c, "w") as o:
            o.write("// Generated by tools/mkcoast.py from %s.\n" % source)
            o.write("// Closed land polygons (even-odd fill), region %.3f..%.3f N, %.3f..%.3f E.\n" % (self.lat0, self.lat1, self.lon0, self.lon1))
            o.write('#include "coast.h"\n\nconst float coast_pts[][2] = {  // lat, lon\n')
            for r in rings:
                o.write("".join("{%.5ff,%.5ff}," % (p[1], p[0]) for p in r) + "\n")
            o.write("};\nconst uint16_t coast_ring_len[] = {" + ",".join(str(len(r)) for r in rings) + "};\n")
            o.write("const int coast_ring_count = %d;\n" % len(rings))
            o.write("const float coast_ring_bbox[][4] = {  // per ring: min lat, min lon, max lat, max lon (lets the rasterizer skip off-screen rings)\n")
            for r in rings:
                o.write("{%.5ff,%.5ff,%.5ff,%.5ff},\n" % (min(p[1] for p in r), min(p[0] for p in r), max(p[1] for p in r), max(p[0] for p in r)))
            o.write("};\n")
        with open(out_h, "w") as h:
            h.write("#pragma once\n#include <stdint.h>\n\n// Generated by tools/mkcoast.py.\n")
            h.write("#define COAST_LAT0 %.4ff  // extent of the polygon data\n#define COAST_LAT1 %.4ff\n" % (self.lat0, self.lat1))
            h.write("#define COAST_LON0 %.4ff\n#define COAST_LON1 %.4ff\n\n" % (self.lon0, self.lon1))
            h.write("// Closed land polygons (implicitly closed, even-odd fill).\n")
            h.write("extern const float coast_pts[][2];          // lat, lon; rings stored back to back\n")
            h.write("extern const uint16_t coast_ring_len[];     // points per ring\nextern const int coast_ring_count;\nextern const float coast_ring_bbox[][4];    // per ring: min lat, min lon, max lat, max lon\n")

    def write_rust(self, rings, path, source="OpenStreetMap coastline (ODbL, (c) OpenStreetMap contributors)"):
        """The same polygons as `write_outputs`, as the Rust firmware's `aiscore::coast` module."""
        with open(path, "w") as o:
            o.write("// Generated by tools/mkcoast.py from %s.\n" % source)
            o.write("// Closed land polygons (even-odd fill), region %.3f..%.3f N, %.3f..%.3f E.\n" % (self.lat0, self.lat1, self.lon0, self.lon1))
            o.write("pub const LAT0: f32 = %.4f;\npub const LAT1: f32 = %.4f;\npub const LON0: f32 = %.4f;\npub const LON1: f32 = %.4f;\n\n" % (self.lat0, self.lat1, self.lon0, self.lon1))
            n = sum(len(r) for r in rings)
            o.write("/// lat, lon; rings stored back to back, implicitly closed, even-odd fill.\npub static PTS: [[f32; 2]; %d] = [\n" % n)
            for r in rings:
                o.write("    " + ", ".join("[%.5f, %.5f]" % (p[1], p[0]) for p in r) + ",\n")
            o.write("];\n\n/// Points per ring.\npub static RING_LEN: [u16; %d] = [%s];\n\n" % (len(rings), ", ".join(str(len(r)) for r in rings)))
            o.write("/// Per ring: min lat, min lon, max lat, max lon (lets the rasterizer skip off-screen rings).\npub static RING_BBOX: [[f32; 4]; %d] = [\n" % len(rings))
            for r in rings:
                o.write("    [%.5f, %.5f, %.5f, %.5f],\n" % (min(p[1] for p in r), min(p[0] for p in r), max(p[1] for p in r), max(p[0] for p in r)))
            o.write("];\n")


def main():
    import os
    src, out = sys.argv[1], sys.argv[2]
    tol = float(sys.argv[3]) if len(sys.argv) > 3 else 0.0002
    box = Box(*(float(v) for v in sys.argv[4:8])) if len(sys.argv) > 7 else Box(37.35, -122.75, 38.05, -122.15)  # default: the SF Bay extract
    ways = ways_from_geojson(json.load(open(src))["features"])
    rings = box.build_rings(ways, tol)
    for lat, lon, land in CHECKS:
        if box.lat0 <= lat <= box.lat1 and box.lon0 <= lon <= box.lon1:
            assert pip(rings, lat, lon) == land, "selftest failed at %.4f,%.4f expected %s" % (lat, lon, "land" if land else "water")
    ok, n = box.selftest_generic(ways, rings)
    # Correct data scores ~0.85 (narrow channels and simplification account for the rest), flipped polygons ~0.
    assert n < 20 or ok >= 0.6 * n, "generic selftest failed: only %d of %d coastline probes on the right side" % (ok, n)
    box.write_outputs(rings, out, os.path.join(os.path.dirname(out) or ".", "coast.h"))
    print("%d rings, %d points, selftest ok (%d of %d coastline probes)" % (len(rings), sum(len(r) for r in rings), ok, n))


if __name__ == "__main__":
    main()
