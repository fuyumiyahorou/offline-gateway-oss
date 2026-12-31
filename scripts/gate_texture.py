"""Precompute the original menu artwork. No game input is read here."""
import hashlib
import json
from gate_art import ART, IDS, originals

WIDTH = 2048
HEIGHT = 144 * ((len(IDS) + 3) // 4)
PLANE = ((WIDTH + 5) // 6) * (HEIGHT // 6) * 16


def layout():
    return {str(key): [6 + i % 4 * 462, 5 + i // 4 * 144]
            for i, key in enumerate(sorted(IDS))}


def metadata(raw):
    return dict(width=WIDTH, height=HEIGHT, block=6, slots=layout(),
                originals=json.loads((ART / "sha256.json").read_bytes()),
                sha256=hashlib.sha256(raw).hexdigest())


def load():
    raw = (ART / "menu.astc").read_bytes()
    manifest = json.loads((ART / "menu.json").read_bytes())
    if len(raw) != PLANE * 2 + 16 or metadata(raw) != manifest:
        raise ValueError("rebuild menu textures from the verified originals")
    return manifest, (raw[16:16+PLANE], raw[16+PLANE:])


def prepare():
    from PIL import Image
    import astc_encoder as astc
    canvas = Image.new("RGBA", (WIDTH, HEIGHT))
    for key, image in originals().items():
        canvas.paste(image, tuple(layout()[str(key)]))
    cfg = astc.ASTCConfig(astc.ASTCProfile.LDR, 6, 6, block_z=1, quality=90,
                          flags=astc.ASTCConfigFlags.USE_DECODE_UNORM8)
    # Stacked RGB and mask planes, each aligned to complete block rows.
    raw = bytes.fromhex("13aba15c060601") + b"".join(
        x.to_bytes(3, "little") for x in (WIDTH, HEIGHT * 2, 1))
    for image in (canvas.convert("RGB"), canvas.getchannel("A")):
        data = image.convert("RGBA").tobytes("raw", "RGBA", 0, -1)
        src = astc.ASTCImage(astc.ASTCType.U8, WIDTH, HEIGHT, 1, data)
        raw += astc.ASTCContext(cfg, threads=8).compress(src, astc.ASTCSwizzle.from_str("RGBA"))
    (ART / "menu.astc").write_bytes(raw)
    (ART / "menu.json").write_text(json.dumps(metadata(raw), indent=2) + "\n", "utf8", newline="\n")
    print(load()[0]["sha256"])


if __name__ == "__main__":
    prepare()
