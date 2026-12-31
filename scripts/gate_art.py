"""Verified gate originals and six locally rendered main-story part headings."""
import hashlib
import json
from pathlib import Path
from math import cos, sin, pi
import colorsys
import random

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


def tile(index, title, sub, font):
    from PIL import Image, ImageDraw, ImageFont
    img = Image.new("RGBA", (1350, 402))
    draw = ImageDraw.Draw(img)
    rand = random.Random(index)
    hue = (0.54 + 0.095*index) % 1

    def color(v, offset=0, saturation=.7):
        return tuple(int(c*255) for c in colorsys.hsv_to_rgb((hue+offset) % 1, saturation, v))

    def pt(r, a):
        return (239+3*r*cos(a), 201+3*r*sin(a))

    for x in range(img.width):
        draw.line((x, 0, x, 402), color(.12+.28*(1-x/1350)**2, .09))
    for _ in range(240):
        x, y = rand.randrange(1350), rand.randrange(402)
        draw.ellipse((x, y, x+3, y+3), fill=color(rand.uniform(.3, 1), 0, .2))
    gold = "#e9c887"
    for r in [49, 52, 61, 75, 101]:
        draw.ellipse((*pt(r*2**.5, 5*pi/4), *pt(r*2**.5, pi/4)), outline=gold, width=2)
    for i in range(72):
        a = i*pi/36
        draw.line((pt(54, a), pt(60 if i % 3 == 0 else 57, a)), gold, 2)
    for i in range(12):
        a = i*pi/6
        for d in (-1, 1):
            b = a+d*pi/12
            for inside, outside, value in [(8, 43, .96), (24, 43, .5), (62, 80, .62)]:
                draw.polygon([pt(inside, a), pt(outside, a), pt((inside+outside)/2, b)],
                             color(value if d == 1 else value*.65, d*.09), "#bdeaff")
    draw.regular_polygon((239, 201, 34), 8, fill=color(.93), outline=gold, width=4)
    for gap in [9, 17]:
        draw.rounded_rectangle((gap, gap, 1349-gap, 401-gap), 14, outline=gold, width=3)
    for y in (75, 330):
        draw.line((479, y, 1265, y), gold, 2)
        draw.regular_polygon((478, y, 9), 4, rotation=45, fill=gold)
    def face(px):
        return ImageFont.truetype(str(font), px) if font else ImageFont.load_default(size=px)

    size = 113
    while size > 5 and draw.textlength(title, face(size)) > 795:
        size -= 3
    for y, text, px, ink in [(174, title, size, "#fff9eb"), (275, sub, 39, gold)]:
        draw.text((873, y), text, ink, font=face(px),
                  anchor="mm", stroke_width=2, stroke_fill="#081328")
    return img.resize((450, 134), Image.Resampling.LANCZOS)


def part_tiles(font, labels):
    if len(labels) != len(LABELS) or not all(isinstance(t, str) and 0 < len(t) <= 24 for t in labels):
        raise ValueError("supply 24 short localized menu titles")
    if not font and any(not label.isascii() for label in labels[6:12]):
        raise ValueError("provide a font for localized part headings")
    return {BASE+i: tile(i, labels[i], sub, font) for i, sub in enumerate(PARTS, 6)}
