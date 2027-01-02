import json
import tempfile
import unittest
from pathlib import Path
from story_overlay import media_key_file


class ModuleDiscovery(unittest.TestCase):
    def test_per_module_override_and_uninstall(self):
        with tempfile.TemporaryDirectory() as temp:
            data = Path(temp) / "data"
            story = data / "dlc" / "example" / "story"
            story.mkdir(parents=True)
            fallback = data / "keys" / "hca-key.json"
            local = story.parent / "keys" / fallback.name
            self.assertIsNone(media_key_file(story))
            for f in (fallback, local):
                f.parent.mkdir()
                f.write_text("{}")
                self.assertEqual(media_key_file(story), f)
            local.unlink()
            self.assertEqual(media_key_file(story), fallback)
            self.assertIsNone(media_key_file(Path(temp) / "external" / "pack"))

    def test_examples_are_inert_field_deltas(self):
        root = Path(__file__).resolve().parents[1] / "docs/examples/mods"
        files = sorted(root.glob("*/mod.json"))
        self.assertEqual(len(files), 2)
        fields = []
        for path in files:
            m = json.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(m["id"], path.parent.name)
            self.assertFalse(m["asset_overrides"])
            fields.append({(p["table"], json.dumps(p["key"], sort_keys=True), field)
                           for p in m["table_patches"] for field in p["set"]})
        self.assertEqual(len(fields[0] & fields[1]), 1)
