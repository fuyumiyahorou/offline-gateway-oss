import unittest
from layered_atlas import ROUTES, compile_routes, plan


class AtlasTests(unittest.TestCase):
    def setUp(self):
        self.layers = [dict(layer=x, id=x, routes={r: [(x, "a"*64)] for r in ROUTES})
                       for x in ("dlc", "mods", "patches", "base")]

    def test_order(self):
        for values in plan(self.layers).values():
            self.assertEqual(list(values), ["base", "patches", "mods", "dlc"])

    def test_replacement_requires_exact_grant(self):
        r = ROUTES[0]
        self.layers[0]["routes"][r].append(("mods", "1"*64))
        with self.assertRaises(ValueError):
            plan(self.layers)
        grants = [(r, "mods", "mods", "dlc")]
        self.assertEqual(plan(self.layers, grants)[r]["mods"][0], "dlc")
        self.layers[0]["routes"][r].append(("mods", "2"*64))
        with self.assertRaises(ValueError):
            plan(self.layers, grants)

    def test_roundtrip(self):
        class Codec:
            def render(self, route, sprites):
                return list(sprites)

            def names(self, route, data):
                return data

        self.assertEqual(len(compile_routes(self.layers, [], Codec())), 2)
        codec = Codec()
        codec.names = lambda r, d: d + d
        with self.assertRaises(ValueError):
            compile_routes(self.layers, [], codec)
