import unittest
from kaleidoscope import sections, join
from gate_art import BASE, SUBTITLES


class GateTests(unittest.TestCase):
    def test_mixed_order(self):
        wars = [{"id": 1000301, "parentWarId": 999900},
                {"id": 1100301, "parentWarId": 1000301},
                {"id": 19180001, "parentWarId": 19002015}]
        spots = [{"id": 5, "warId": 1100301}, {"id": 6, "warId": 19180001}]
        quests = [{"id": 1603000102, "priority": 5, "spotId": 5, "scriptQuestId": 3000102},
                  {"id": 94009601, "priority": 3, "spotId": 6, "scriptQuestId": 94000401},
                  {"id": 94009602, "priority": 2, "spotId": 6, "scriptQuestId": 0}]
        names = ["0300010231.txt", "0300010210.txt", "9400040110.txt", "0300010230.txt"]
        self.assertEqual(list(sections(wars, spots, quests, names)), [
            (1000301, 1603000102, ["0300010210", "0300010230", "0300010231"]),
            (19180001, 94009601, ["9400040110"])])

    def test_join(self):
        data = join([b"[branch exit]\n[label exit]\nPRE\n[end]",
                     b"[branch exit]\n[label exit]\nPOST\n[end]"])
        self.assertEqual(data.count(b"[end]"), 1)
        self.assertLess(data.index(b"PRE"), data.index(b"POST"))
        self.assertEqual(data.count(b"kg1_exit"), 2)
        self.assertEqual(data.count(b" exit]"), 2)
        self.assertEqual(join([b"[skip false]Scene[end]"]), b"Scene[end]")

    def test_art(self):
        self.assertEqual(BASE, 17500000)
        self.assertEqual(len(SUBTITLES), 24)
        self.assertEqual(len(set(SUBTITLES)), 12)
