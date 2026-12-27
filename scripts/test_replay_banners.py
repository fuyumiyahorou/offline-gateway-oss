import unittest

from replay_banners import repair, restore_root


class BannerTests(unittest.TestCase):
    def setUp(self):
        self.wars = [{"id": 9, "bannerId": 90}, {"id": 1, "bannerId": 42},
                     {"id": 101, "bannerId": 91, "parentWarId": 9}]
        self.pages = [[dict(name="root", width=10, height=5)],
                      [dict(name="questboard_cap42", width=20, height=6, x=3)]]

    def resolve(self, pages):
        return repair(self.wars, pages, 9, 100, {"9": "root"})

    def test_aliases_keep_page_and_rect(self):
        result = self.resolve(self.pages)
        for page, banner in zip(result, [90, 91]):
            self.assertEqual(page[1:], [dict(page[0], name=prefix + str(banner))
                                        for prefix in ("chaldea_category_", "questboard_cap")])
        self.assertEqual(self.resolve(result), result)
        self.assertEqual(list(map(len, self.pages)), [1, 1])

    def test_restore_root(self):
        old = self.resolve(self.pages)
        old[1].append(dict(name="saved", width=12, height=7, paddingTop=3))
        new = restore_root(self.wars, old, 9, "saved")
        self.assertEqual(new[0], self.pages[0])
        self.assertEqual(new[1][:-2], old[1])
        self.assertEqual(new[1][-1]["paddingTop"], 3)
        self.assertEqual(new, restore_root(self.wars, new, 9, "saved"))
        with self.assertRaises(ValueError):
            restore_root(self.wars, old, 9, "absent")

    def test_missing_source(self):
        with self.assertRaisesRegex(ValueError, "missing"):
            self.resolve(self.pages[:1])

    def test_conflicting_alias(self):
        self.pages[0].append(dict(name="questboard_cap91", width=20, height=6))
        with self.assertRaisesRegex(ValueError, "conflicting"):
            self.resolve(self.pages)


if __name__ == "__main__":
    unittest.main()
