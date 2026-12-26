"""Offline adapter tests. Run with python -B scripts/test_kag2ir.py."""
import json
import shutil
import tempfile
import unittest
from pathlib import Path
from io import BytesIO

import kag2ir
from story_images import planes
from PIL import Image
import story_sound
import struct
import wave
import subprocess


class AdapterTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.src = self.root/"source"
        self.src.mkdir()
        self.output = self.root/"out"

    def compile(self, *options):
        kag2ir.main([str(self.src), str(self.output), *options])
        return json.loads((self.output/"story.json").read_bytes())

    def test_encodings(self):
        for codec, word in [("utf-8","signal"), ("utf-16le","signal"),
                            ("shift-jis","±"), ("gbk","±")]:
            data = ("*start|"+word+"\n"+word+"[p]").encode(codec)
            self.assertIn(word, kag2ir.decode(data, codec))
            if codec.startswith("utf"):
                self.assertIn(word, kag2ir.decode(data, "auto"))
        # Distinct byte representations of the same mathematical sign.
        self.assertEqual(kag2ir.decode(bytes.fromhex("817d"), "shift-jis"), "±")
        self.assertEqual(kag2ir.decode(bytes.fromhex("a1c0"), "gbk"), "±")
        with self.assertRaises(ValueError):
            kag2ir.decode(b"\x82\xa0", "auto")

    def test_example(self):
        sample = Path(__file__).resolve().parents[1]/"examples/signal"
        for file in [*sample.glob("*.ks"), *sample.glob("*.json")]:
            shutil.copyfile(file, self.src/file.name)
        (self.src/"assets").mkdir()
        for name in ["day.png","dusk.png","watch.png","smile.png","probe440.wav","probe880.wav"]:
            (self.src/"assets"/name).write_bytes(name.encode())
        story = self.compile()
        start, lost, channel, home = story["scenes"]
        self.assertEqual([c["goto_scene"] for c in start["choices"]], ["lost","channel"])
        self.assertEqual(channel["require_flags"], {"f.level":2,"f.reply":True})
        self.assertEqual(channel["battle_encounter"]["hp"], 3)
        self.assertEqual(lost["ending_id"], "bad")
        self.assertEqual(home["ending_id"], "true")
        self.assertEqual(len(json.loads((self.output/"assets.json").read_bytes())), 6)
        self.assertEqual([e["op"] for e in start["timeline"]],
                         ["back","show","sound","speaker","back","show","stop_bgm","sound"])

    def test_native_audio(self):
        sample = Path(__file__).resolve().parents[1]/"examples/signal/macro-map.json"
        shutil.copyfile(sample, self.src/sample.name)
        (self.src/"a.ks").write_text("""*start
@music id=Track_A
@effect id=Pulse
One[p]
[effectoff id=Pulse][musicoff id=Track_A][native_bgm cue=Track_B]
Two[p]
@stop_native_bgm cue=Track_B
""", "utf8")
        (self.src/"hooks.json").write_text('{"start":{"ending_id":"done"}}')
        scene = self.compile()["scenes"][0]
        self.assertEqual(scene["timeline"], [
            dict(at=0, op="native_bgm", cue="Track_A"),
            dict(at=0, op="native_se", cue="Pulse"),
            dict(at=1, op="stop_native_se", cue="Pulse"),
            dict(at=1, op="stop_native_bgm", cue="Track_A"),
            dict(at=1, op="native_bgm", cue="Track_B"),
            dict(at=2, op="stop_native_bgm", cue="Track_B"),
        ])
        self.assertEqual(json.loads((self.output/"assets.json").read_bytes()), {})

    def test_native_audio_rejects_files_and_injection(self):
        for op in ("native_bgm", "native_se", "stop_native_bgm", "stop_native_se"):
            for args in ({}, {"cue": "a"*65}, {"cue": "cue]"}, {"cue": "a.wav"},
                         {"cue": "a", "storage": "a.wav"}, {"cue": "a b"}):
                with self.subTest(op=op, args=args), self.assertRaises(ValueError):
                    kag2ir.Importer.event(None, op, args)

    def test_extended_audio_and_voice_tags(self):
        (self.src/"story.ks").write_text("""*start
@bgm cue=BGM_EVENT_91234 storage=music.wav
@se cue=AA_switchtest storage=click.wav
@voice bank=900123 cue=0_B000 storage=voice.wav
One[p]
@voice bank=900123 cue=0_B001 storage=voice.wav
Two[p]
@stopbgm cue=BGM_EVENT_91234
""", "utf8")
        (self.src/"hooks.json").write_text('{"start":{"ending_id":"done"}}', "utf8")
        for name in ("music.wav", "click.wav", "voice.wav"):
            (self.src/name).write_bytes(name.encode())
        scene = self.compile()["scenes"][0]
        events = scene["timeline"]
        self.assertEqual([event["op"] for event in events],
                         ["sound", "sound", "voice", "voice", "stop_bgm"])
        self.assertEqual(events[2]["bank"], 900123)
        self.assertEqual(events[3]["cue"], "0_B001")
        self.assertEqual(events[1]["cue"], "AA_switchtest")
        for args in ({"bank":"900123", "cue":"0_B000", "other":"x"},
                     {"bank":"0900123", "cue":"0_B000"},
                     {"bank":"900123", "cue":"0_B01"}):
            with self.subTest(args=args), self.assertRaises(ValueError):
                kag2ir.Importer.event(None, "voice", args)

    def test_conditions_and_pages(self):
        (self.src/"a.ks").write_text("""*start|Rise
#Guide
[eval exp="f.x=1"][eval exp="f.x+=2"]
[if exp="f.x<2"]low[elsif exp="f.x==2"]mid[else]up[r]now[endif][l]go[cm]on[er]
@sel text="next" target=*end
*end
ok[p]
""","utf8")
        (self.src/"macro-map.json").write_text('{"sel":"select"}')
        (self.src/"hooks.json").write_text('{"end":{"ending_id":"done"}}')
        scene = self.compile()["scenes"][0]
        self.assertEqual(scene["dialogue"], ["up\nnow","go","on"])
        self.assertEqual(scene["set_flags"], {"f.x":3})

    def test_hooks_override_flow_without_editing_source(self):
        original = """*start
Wake[p]
*fork
[link target=*stop]Go[endlink][s]
*stop
[eval exp="f.x=1"][jump target=*tail]
*tail
[s]
"""
        source = self.src/"story.ks"
        source.write_text(original, "utf8")
        battle = {"name":"Gate", "hp":1, "source_quest":94061636}
        (self.src/"hooks.json").write_text(json.dumps({
            "fork":{"battle_encounter":battle},
            "stop":{"ending_id":"done"}}))
        story = self.compile()
        start, gate, choice, end = story["scenes"]
        self.assertEqual(start["goto_scene"],gate["id"])
        self.assertEqual(gate["battle_encounter"],battle)
        self.assertEqual(gate["goto_scene"],choice["id"])
        self.assertEqual(choice["choices"][0]["goto_scene"],end["id"])
        self.assertEqual(end["ending_id"],"done")
        self.assertNotIn("goto_scene",end)
        self.assertIn("rewind_id", story)
        self.assertEqual(source.read_text("utf8"),original)

    def test_terminal_combat_hook(self):
        (self.src/"story.ks").write_text("*start\n[s]\n*end\nDone[p]", "utf8")
        (self.src/"hooks.json").write_text(json.dumps({
            "start":{"battle_encounter":{"name":"Gate","hp":1,"source_quest":94061636},
                     "goto_scene":"*end"},
            "end":{"ending_id":"done"}}))
        self.assertEqual(self.compile()["scenes"][0]["goto_scene"], "end")

    def test_untrusted_input(self):
        (self.root/"outside.png").write_bytes(b"opaque")
        for block in ['[eval exp="f.x=run()"]', '[jump target=*missing]',
                      '[jump target=*start]', '[bg storage=../outside.png]',
                      '[unknown]', '[else]', '[if exp="true"]']:
            (self.src/"a.ks").write_text("*start\n"+block, "utf8")
            with self.assertRaises(ValueError):
                self.compile()
            self.assertFalse(self.output.exists())

    def test_hca_payload_and_slot_limit(self):
        # Programmatic isolated impulse, no source recording.
        buf = BytesIO()
        with wave.open(buf, "wb") as f:
            f.setparams((1,2,44100,0,"NONE",""))
            f.writeframes(struct.pack("<h", 15000) + bytes(8818))
        hca = story_sound.encode(buf.getvalue())
        raw = subprocess.run(["ffmpeg","-v","error","-f","hca","-i","pipe:0","-f","s16le","pipe:1"],
                             input=hca, capture_output=True, check=True, timeout=10).stdout
        self.assertTrue(any(raw))
        self.assertEqual(story_sound.sample_count(hca), 4410)
        class TinySlot:
            @staticmethod
            def audio_layout():
                return bytearray(b"AFS2"+bytes(40)), b"slot", 0, 44, {}
        with self.assertRaisesRegex(ValueError, "slot"):
            story_sound.pack(TinySlot, "cue", "sheet", buf.getvalue())

    def test_planes(self):
        for fmt in ("JPEG", "PNG"):
            out = BytesIO()
            Image.new("RGB", (40,20), "navy").save(out,fmt)
            self.assertEqual(planes(out.getvalue(),False)[""].size,(1920,1080))
            with self.assertRaises(ValueError):
                planes(out.getvalue(),True)
        fig = Image.new("RGBA", (128,128))
        fig.paste((5,160,230,255),(25,25,100,100))
        out = BytesIO()
        fig.save(out,"PNG")
        parts = planes(out.getvalue(),True)
        self.assertEqual(parts["a"].getpixel((1,1)),0)
        self.assertEqual(parts["a"].getpixel((512,512)),255)


if __name__ == "__main__":
    unittest.main()
