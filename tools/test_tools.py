"""Tests for the pure parts of tools/mkcoast.py and tools/region.py (no network). Run with esp-idf/tools/test.sh or `python3 -I tools/test_tools.py`."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import mkcoast as m  # noqa: E402
import region  # noqa: E402


class CoastPipeline(unittest.TestCase):
    def setUp(self):
        self.box = m.Box(37.0, -123.0, 38.0, -122.0)

    def rings_for(self, way):
        return self.box.build_rings([way], 0.0001)

    def test_land_is_on_the_left_of_the_way(self):
        east = [(-123.2 + i * 0.05, 37.5) for i in range(30)]       # west to east across the box: land to the north
        rings = self.rings_for(east)
        self.assertTrue(m.pip(rings, 37.8, -122.5))
        self.assertFalse(m.pip(rings, 37.2, -122.5))
        west = list(reversed(east))                                  # the other way round: land to the south
        rings = self.rings_for(west)
        self.assertFalse(m.pip(rings, 37.8, -122.5))
        self.assertTrue(m.pip(rings, 37.2, -122.5))

    def test_island_is_land_inside_water_outside(self):
        island = [(-122.6, 37.4), (-122.4, 37.4), (-122.4, 37.6), (-122.6, 37.6), (-122.6, 37.4)]
        rings = self.rings_for(island)
        self.assertTrue(m.pip(rings, 37.5, -122.5))
        self.assertFalse(m.pip(rings, 37.8, -122.5))

    def test_ways_that_share_end_points_are_stitched(self):
        a = [(-123.2, 37.5), (-122.7, 37.5)]
        b = [(-122.7, 37.5), (-121.8, 37.5)]
        self.assertEqual(len(m.stitch([a, b])), 1)

    def test_generic_self_test_accepts_good_and_rejects_flipped_data(self):
        way = [(-123.2 + i * 0.02, 37.5 + 0.1 * (i % 2)) for i in range(80)]
        ok, n = self.box.selftest_generic([way], self.rings_for(way))
        self.assertGreaterEqual(n, 20)
        self.assertGreaterEqual(ok, 0.6 * n)
        flipped = list(reversed(way))
        ok, n = self.box.selftest_generic([flipped], self.rings_for(way))   # polygons built for the other direction
        self.assertLess(ok, 0.6 * n)

    def test_simplification_keeps_the_ends_and_drops_collinear_points(self):
        line = [(0.0, 0.0), (1.0, 0.00001), (2.0, 0.0), (3.0, 0.0)]
        out = m.dp(line, 0.001)
        self.assertEqual(out, [(0.0, 0.0), (3.0, 0.0)])


class RegionTool(unittest.TestCase):
    def test_box_is_centred_and_sized_in_km(self):
        s, w, n, e = region.box_around(51.95, 4.10, 28)
        self.assertAlmostEqual((s + n) / 2, 51.95, places=2)
        self.assertAlmostEqual((w + e) / 2, 4.10, places=2)
        self.assertAlmostEqual((n - s) * region.KM_PER_DEG / 2, 28, delta=0.2)
        self.assertGreater(e - w, n - s)  # longitude degrees are shorter than latitude degrees away from the equator


class RustOutput(unittest.TestCase):
    def test_region_rs_and_coast_rs(self):
        import tempfile
        feed = (37.4, -122.7, 38.0, -122.2)
        lat, lon, cos, portrait, landscape = region.view_constants(feed)
        self.assertAlmostEqual(lat, 37.7)
        self.assertAlmostEqual(cos, 0.79, places=2)
        self.assertGreater(portrait, landscape)  # the feed box is taller than wide: portrait fits it at a larger scale
        with tempfile.TemporaryDirectory() as d:
            region.write_region_rs(os.path.join(d, "region.rs"), feed, "Test")
            text = open(os.path.join(d, "region.rs")).read()
            self.assertIn("pub const FEED: [f32; 4] = [37.4, -122.7, 38.0, -122.2];", text)
            self.assertIn("pub const PORTRAIT_SCALE", text)
            box = m.Box(37.0, -123.0, 38.0, -122.0)
            ring = [(-122.5, 37.2), (-122.5, 37.6), (-122.1, 37.6), (-122.1, 37.2)]  # lon, lat like the rest of the pipeline
            box.write_rust([ring], os.path.join(d, "coast.rs"))
            c = open(os.path.join(d, "coast.rs")).read()
            self.assertIn("pub static PTS: [[f32; 2]; 4]", c)
            self.assertIn("pub static RING_LEN: [u16; 1] = [4];", c)
            self.assertIn("[37.20000, -122.50000]", c)
            self.assertIn("pub static RING_BBOX: [[f32; 4]; 1]", c)


if __name__ == "__main__":
    unittest.main()
