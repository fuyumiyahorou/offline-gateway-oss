import unittest
from kaleidoscope import sections, join, race_teams, race_variant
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

    def test_race_inventory_preserves_team_order_across_rounds(self):
        events = []
        for event in (80064, 80065):
            for stage in range(1, 5):
                for rank in range(1, 7):
                    events.append(dict(eventId=event, playType=1, targetId=event*100+stage,
                                       args=rank, scriptIds=[10, 12, 13, 11, 14, 15]))
                events.append(dict(eventId=event, playType=2, scriptIds=[0]))
        races = {19180064, 19180065}
        teams = list(race_teams(events[::-1], races, {}))
        self.assertEqual(len(teams), 12)
        for war in races:
            self.assertEqual([sid for w, _, sid, _ in teams if w == war],
                             ["10", "12", "13", "11", "14", "15"])
        self.assertFalse(list(race_teams(events, set(), {})))
        events[1]["scriptIds"] = list(range(20, 26))
        with self.assertRaises(ValueError):
            list(race_teams(events, races, {}))

    def test_race_deterministic_dispatch(self):
        original = (b"[branch win PM4 1][tapSkip next][label next][branch finish]"
                    b"[label win][label finish][branch talk PM4 1][branch end]"
                    b"[label talk][flagRandom v 1 3][branch c v 3][branch a v 1][branch b v 2]"
                    b"[label a]A[branch end][label b]B[branch end][label c]C[label end][end]")
        for choice in range(4):
            scene = race_variant(original, choice)
            self.assertNotIn(b"PM4", scene)
            self.assertNotIn(b"flagRandom", scene)
            self.assertIn(b"[tapSkip next]", scene)
            self.assertEqual(b"[branch win]" in scene, bool(choice))
            self.assertEqual(b"[branch talk]" in scene, bool(choice))
            for i, name in enumerate((b"a", b"b", b"c"), 1):
                self.assertEqual(b"[branch "+name+b"]" in scene, i == choice)
        for bad in (b"[end]", original.replace(b"[label a]", b""),
                    original.replace(b"[branch c v 3]", b"")):
            with self.assertRaises(ValueError):
                race_variant(bad, 1)
