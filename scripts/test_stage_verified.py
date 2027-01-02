import json
from pathlib import Path
import tempfile
import unittest

from stage_verified import digest, stage


class VerifiedStage(unittest.TestCase):
    def test_no_stale_content(self):
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp) / "source"
            src.mkdir()
            target = Path(tmp) / "new"
            item = src / "sample"
            item.write_bytes(b"current")
            index = src / "SHA256.json"
            index.write_text(json.dumps({"sample": digest(item)}))
            pin = digest(index)
            self.assertRaises(ValueError, stage, src, "old", target)
            extra = src / "old"
            extra.write_bytes(b"previous")
            self.assertRaises(ValueError, stage, src, pin, target)
            extra.unlink()
            item.write_bytes(b"previous")
            self.assertRaises(ValueError, stage, src, pin, target)
            self.assertFalse(target.exists())
            item.write_bytes(b"current")
            self.assertEqual(stage(src, pin, target), 1)
            self.assertEqual(list(target.iterdir()), [target / "sample"])
            self.assertRaises(ValueError, stage, src, pin, target)
            item.unlink()
            self.assertRaises(ValueError, stage, src, pin)


if __name__ == "__main__":
    unittest.main()
