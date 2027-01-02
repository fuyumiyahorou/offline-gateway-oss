"""Verified gate originals with reserved label slots for legacy part headings."""
import hashlib
import json
from pathlib import Path

BASE = 17_500_000
ART = Path(__file__).resolve().parents[1] / "assets" / "gate"
IDS = (*range(BASE, BASE+6), *range(BASE+12, BASE+24), *range(19002015, 19002027))
PARTS = ["PART I", "EPIC OF REMNANT", "PART II", "ORDEAL CALL", "MAIN INTERLUDE", "AFTER STORY"]
LABELS = ["Kaleidoscope Gate", "Main Replay", "Event Archive", "Main Story",
          "Event Stories", "Story DLC", *PARTS, *map(str, range(2015, 2027))]


def originals():
    from PIL import Image
    from io import BytesIO
    hashes = json.loads((ART / "sha256.json").read_bytes())
    if set(hashes) != {f"{key}.png" for key in IDS}:
        raise ValueError("gate art inventory mismatch")
    result = {}
    for key in IDS:
        name = f"{key}.png"
        data = (ART / name).read_bytes()
        if hashlib.sha256(data).hexdigest() != hashes[name]:
            raise ValueError("gate art digest mismatch: " + name)
        with Image.open(BytesIO(data)) as image:
            if (image.format, image.mode, image.size) != ("PNG", "RGBA", (450, 134)):
                raise ValueError("invalid gate art: " + name)
            result[key] = image.copy()
    return result


def validate_labels(labels):
    if len(labels) != len(LABELS) or not all(isinstance(t, str) and 0 < len(t) <= 24 for t in labels):
        raise ValueError("supply 24 short localized menu titles")
