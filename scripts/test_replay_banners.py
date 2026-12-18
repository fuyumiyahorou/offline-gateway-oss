import unittest

from replay_banners import repair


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

    def test_missing_source(self):
        with self.assertRaisesRegex(ValueError, "missing"):
            self.resolve(self.pages[:1])

    def test_conflicting_alias(self):
        self.pages[0].append(dict(name="questboard_cap91", width=20, height=6))
        with self.assertRaisesRegex(ValueError, "conflicting"):
            self.resolve(self.pages)


if __name__ == "__main__":
    unittest.main()
