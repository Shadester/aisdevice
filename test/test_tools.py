"""Tests for the pure parts of tools/mkcoast.py and tools/region.py (no network). Run with tools/test.sh."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "tools"))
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
        s, w, n, e = region.box_around(57.7, 11.97, 28)
        self.assertAlmostEqual((s + n) / 2, 57.7, places=2)
        self.assertAlmostEqual((w + e) / 2, 11.97, places=2)
        self.assertAlmostEqual((n - s) * region.KM_PER_DEG / 2, 28, delta=0.2)
        self.assertGreater(e - w, n - s)  # longitude degrees are shorter than latitude degrees away from the equator


if __name__ == "__main__":
    unittest.main()
