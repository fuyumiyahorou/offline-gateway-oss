"""Generated identifiers only; no game assets or keys."""

import unittest

import story_voice_banks


class RebankTests(unittest.TestCase):
    def test_splits_chapters_and_reuses_repeated_cue(self):
        story = {"scenes": [
            {"id": "first", "timeline": [
                {"op": "voice", "bank": 800000, "cue": "0_B048", "file": "a.wav"},
                {"op": "voice", "bank": 800000, "cue": "0_B051", "file": "b.wav"},
                {"op": "voice", "bank": 800000, "cue": "0_B048", "file": "a.wav"}]},
            {"id": "second", "timeline": [
                {"op": "voice", "bank": 800000, "cue": "0_B060", "file": "c.wav"},
                {"op": "voice", "bank": 810000, "cue": "0_V079", "file": "d.wav"}]}]}
        result, groups = story_voice_banks.rebank(story, 900100)
        first = result["scenes"][0]["timeline"]
        second = result["scenes"][1]["timeline"]
        self.assertEqual([(e["bank"], e["cue"]) for e in first],
                         [(900100, "0_B000"), (900100, "0_B001"), (900100, "0_B000")])
        self.assertEqual([(e["bank"], e["cue"]) for e in second],
                         [(900101, "0_B000"), (900102, "0_V000")])
        self.assertEqual([group["cue_count"] for group in groups], [2, 1, 1])
        self.assertEqual(story["scenes"][0]["timeline"][0]["cue"], "0_B048")

    def test_refuses_conflicting_or_colliding_banks(self):
        story = {"scenes": [{"id": "x", "timeline": [
            {"op": "voice", "bank": 800000, "cue": "0_B051", "file": "a.wav"},
            {"op": "voice", "bank": 800000, "cue": "0_B051", "file": "b.wav"}]}]}
        with self.assertRaisesRegex(ValueError, "conflicting"):
            story_voice_banks.rebank(story, 900100)
        with self.assertRaisesRegex(ValueError, "collides"):
            story_voice_banks.rebank(story, 800000)


if __name__ == "__main__":
    unittest.main()
