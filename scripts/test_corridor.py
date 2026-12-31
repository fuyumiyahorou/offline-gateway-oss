import itertools
from pathlib import Path
import re
import unittest
from corridor import RELICS, POOLS, candidate, display_name, party, story


class CorridorTests(unittest.TestCase):
    def test_short_prefix_preserves_identity(self):
        self.assertEqual(display_name("A·Beta"), "A·Beta")
        self.assertEqual(display_name("Alpha·Beta"), "Alpha")

    def test_all_shells_are_locked_and_disjoint(self):
        pack = story({i: f"Actor {i}" for i in range(1, 8)})
        ids = {pack["war_id"]}
        keys = set()
        for scene in pack["scenes"]:
            self.assertNotIn(scene["id"], keys)
            keys.add(scene["id"])
            values = [scene[k] for k in ("spot_id", "script_id", "quest_id")]
            if "battle_encounter" in scene:
                values.append(scene["quest_id"] + 1)
                battle = scene["battle_encounter"]
                self.assertEqual(len(battle["npcs"]), 3)
                self.assertEqual(battle["party_mode"], "locked_npc_only")
                self.assertEqual(len({m["svt_id"] for m in battle["npcs"]}), len(battle["npcs"]))
            for value in values:
                self.assertNotIn(value, ids)
                ids.add(value)
            if scene.get("choices"):
                if scene["id"].startswith("prize-"):
                    _, team, size, swap = scene["id"].split("-")
                    members = party(int(team), int(size), int(swap), 4, False, 0)
                    labels = [c["label"] for c in scene["choices"]]
                    self.assertEqual(len(labels), 4)
                    self.assertEqual(labels[:-1], [f"Actor {m['svt_id']//100000}" for m in members])
                    self.assertIn("10000 QP", labels[-1])
                else:
                    self.assertEqual(len(scene["choices"]), 3)
        self.assertEqual(sum(k.startswith("prize-") for k in keys), 40)
        labels = {c["label"] for p in pack["scenes"] for c in p.get("choices", [])}
        bag = {p["dialogue"][0] for p in pack["scenes"] if p["id"].startswith("bag-")}
        self.assertEqual(len(set(itertools.chain(*RELICS)) & labels & bag), 15)
        self.assertEqual(sum(k.startswith("fight-") for k in keys), 880)

    def test_only_final_battles_play_the_matching_prize(self):
        from story_overlay import add_final_scripts
        pack = story({i: f"Actor {i}" for i in range(1, 8)})
        base = pack["native"]["script_base"]
        scripts = {f"{base+i:08}10": scene["id"] for i, scene in enumerate(pack["scenes"])}
        add_final_scripts(pack, scripts)
        self.assertEqual(sum(k.endswith("11") for k in scripts), 320)
        for i, scene in enumerate(pack["scenes"]):
            epilogue = scripts.get(f"{base+i:08}11")
            if scene["id"].startswith("final-"):
                self.assertEqual(epilogue, "prize-" + "-".join(scene["id"].split("-")[1:4]))
                self.assertTrue(all(m["level"] == 60 for m in scene["battle_encounter"]["npcs"]))
            else:
                self.assertIsNone(epilogue)

    def test_replacement_pages_match_the_runtime(self):
        source = Path(__file__).resolve().parents[1] / "crates/story-dlc/src/runtime/corridor.rs"
        data = source.read_text(encoding="utf8").split("const TRIOS:")[1].split("=", 1)[1].split(";")[0]
        self.assertEqual(list(map(int, re.findall(r"\d+", data))), list(itertools.chain(*POOLS)))
        pages = {s["id"]: s for s in story({i: str(i) for i in range(1, 8)})["scenes"]}
        for team, trio in enumerate(POOLS):
            for floor in (1, 2, 4, 6, 7, 9, 10):
                guest = candidate(team, floor)
                self.assertNotIn(guest, trio)
                for swap in (0, 1):
                    p = pages[f"replace-{team}-{swap}-{guest}"]
                    self.assertEqual([int(c["label"][-1]) for c in p["choices"]],
                                     list(reversed(trio) if swap else trio))
        with self.assertRaises(ValueError):
            party(0, 4, 0, 0, 0, 0)

    def test_temporary_ally(self):
        for team, size, swap in itertools.product(range(len(POOLS)), [3], range(2)):
            args = (team, size, swap, 4, True, POOLS[team][0])
            normal, borrowed = party(*args), party(*args, aid=True)
            self.assertEqual(borrowed[1]["svt_id"], 700100)
            self.assertEqual(normal[:1]+normal[2:], borrowed[:1]+borrowed[2:])

    def test_position_and_growth(self):
        for team, size in itertools.product(range(len(POOLS)), [3]):
            a = party(team, size, 0, 0, 0, 0)
            b = party(team, size, 1, 4, 1, POOLS[team][0])
            self.assertEqual(a[0]["svt_id"], b[-1]["svt_id"])
            self.assertEqual(b[-1]["np_level"], 2)
            self.assertEqual(b[0]["equip"]["svt_id"], 9400180)
            self.assertTrue(all(m["level"] == 60 for m in b))
            for m in b:
                self.assertEqual(m["ascension"], 4 if m["svt_id"] == 600100 else 3)
