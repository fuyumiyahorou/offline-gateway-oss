import unittest
from kaleidoscope import sections, join, race_teams, race_variant
from gate_art import IDS, LABELS, originals, validate_labels
from story_overlay import atlas
from types import SimpleNamespace as NS
from unittest.mock import Mock, patch
import json
from pathlib import Path
import sqlite3
import tempfile
import story_overlay


class GateTests(unittest.TestCase):
    def test_reader_skips_profile_setup_but_keeps_story_choices(self):
        part = b"[input name]\n[input selectBranch]\n[end]"
        self.assertEqual(join([part]), b"\n[input selectBranch]\n[end]")
        self.assertNotIn(b"[input name]", join([part, part]))

    def test_gate_only_needs_no_script_inputs(self):
        codec = NS(index=lambda: b"index", bundles=lambda: {"Banner/DownloadBanner": b"base"})
        with tempfile.TemporaryDirectory() as tmp, patch(
                "story_overlay.compile_banner", return_value=b"art"), patch(
                "story_overlay.scripts", side_effect=AssertionError("unexpected AVG access")):
            dest = Path(tmp) / "menu"
            story_overlay.build(codec, dest, [], {}, gate_only=True)
            manifest = json.loads((dest / "overlay.json").read_bytes())
            self.assertEqual(manifest["bundles"], {"Banner/DownloadBanner": story_overlay.digest(b"art")})
            self.assertTrue(manifest["gate_art"])
            self.assertNotIn("gate", manifest)
            self.assertFalse(manifest["packs"] or manifest["additions"])
            with self.assertRaises(ValueError):
                story_overlay.build(codec, dest, [], {}, gate_only=True, gate_master=Path(tmp))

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
        art = originals()
        self.assertEqual(len(art), 30)
        self.assertEqual(set(art), set(IDS))
        self.assertEqual(len({im.tobytes() for im in art.values()}), 30)
        validate_labels(LABELS)
        with self.assertRaises(ValueError):
            validate_labels(LABELS[:-1])
        self.assertFalse(art.keys() & set(range(17500006, 17500012)))

    def test_default_reader_with_and_without_mounted_pack(self):
        import msgpack
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            db = root / "master.sqlite"
            conn = sqlite3.connect(db)
            conn.execute("CREATE TABLE canonical(name TEXT, part INTEGER, data BLOB)")
            for table, rows in {
                "mstWar": [{"id": 19180001, "parentWarId": 19002015}],
                "mstSpot": [{"id": 6, "warId": 19180001}],
                "mstQuest": [{"id": 94009602, "name": "Test", "priority": 2,
                              "spotId": 6, "scriptQuestId": 0}],
                "mstEventScript": []
            }.items():
                conn.execute("INSERT INTO canonical VALUES(?,0,?)", (table, msgpack.packb(rows)))
            conn.commit()
            conn.close()
            pack = root / "pack"
            (pack / "avg").mkdir(parents=True)
            ir = dict(native={}, pack_id="test", war_id=1810000000, scenes=[])
            files = {"story.json": json.dumps(ir).encode(), "avg/0190000010.txt": b"[end]"}
            for path, data in files.items():
                (pack / path).write_bytes(data)
            hashes = {path: story_overlay.digest(data) for path, data in files.items()}
            (pack / "dlc.json").write_text(json.dumps(dict(enabled=True, sha256=hashes)))
            codec = NS(script_names=lambda: ["9400960210.txt"],
                       read_scripts=lambda ids: [(sid, b"[end]") for sid in ids],
                       index=lambda: b"base", bundles=lambda: {"Banner/DownloadBanner": b"base"})
            for reader, dlc in [(True, False), (True, True), (False, True)]:
                dest = root / f"out-{reader}-{dlc}"
                with patch("story_overlay.scripts", return_value={}), patch(
                        "story_overlay.compile_banner", return_value=b"atlas") as atlas_call:
                    story_overlay.build(codec, dest, [pack] if dlc else [],
                                        {"test": Path(__file__).resolve().parents[1] / "assets/gate" / "17500000.png"} if dlc else {},
                                        gate_master=db if reader else None)
                art = atlas_call.call_args.args[-1]
                self.assertTrue(set(IDS) <= art.keys())
                self.assertEqual(len(art), 30 + dlc)
                overlay = json.loads((dest / "overlay.json").read_bytes())
                self.assertTrue(overlay["gate_art"])
                self.assertEqual("gate" in overlay, reader)
                self.assertEqual("test" in overlay["packs"], dlc)

    def test_atlas_replaces_owned_sprites_across_pages(self):
        def texture(offset):
            tex = NS(m_TextureFormat=50, m_Width=2048, m_Height=144,
                     m_StreamData=NS(offset=offset, size=3), save=Mock())
            return NS(read=lambda: tex)

        names = {prefix+str(i) for i in IDS
                 for prefix in ("questboard_cap", "chaldea_category_")}
        pages = [(Mock(), {"mSprites": [{"name": n} for n in names]}, []),
                 (Mock(), {"mSprites": [{"name": "questboard_cap19002015"},
                                        {"name": "chapter"}]}, [texture(0), texture(3)])]
        env = NS(file=NS(files={"page.resS": NS(bytes=b"abcdef", flags=0)}))
        planes = []
        codec = NS(open=lambda *_: env, pages=lambda _: pages,
                   reader=lambda data: NS(bytes=data), pack=lambda *_: b"ok",
                   compress=lambda im, *_: planes.append(im) or b"abc")
        art = originals()
        self.assertEqual(atlas(codec, b"base", art), b"ok")
        rows = [s for _, page, _ in pages for s in page["mSprites"]]
        self.assertCountEqual([s["name"] for s in rows], [*names, "chapter"])
        for key, im in art.items():
            a, b = [next(s for s in rows if s["name"] == prefix+str(key))
                    for prefix in ("questboard_cap", "chaldea_category_")]
            x, y = a["x"], a["y"]-144
            self.assertEqual((a["x"], a["y"]), (b["x"], b["y"]))
            box = (x, y, x+450, y+134)
            self.assertEqual(planes[0].crop(box).convert("RGB").tobytes(), im.convert("RGB").tobytes())
            self.assertEqual(planes[1].crop(box).getchannel("R").tobytes(), im.getchannel("A").tobytes())
        pages[-1][1]["mSprites"].append({"name":"questboard_cap777"})
        with self.assertRaisesRegex(ValueError, "duplicate sprite"):
            atlas(codec, b"base", {777: art[17500000]})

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
