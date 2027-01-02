"""Build a private native overlay with the operator's local resource codec."""
import argparse
import copy
import csv
import hashlib
import json
import re
import tempfile
from pathlib import Path

from gate_art import IDS, LABELS, originals


def digest(data):
    return hashlib.sha256(data).hexdigest()


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def reserved_bgm(cue):
    return bool(re.fullmatch(r"BGM_EVENT_(?:9[0-9]{2,4}|[A-Z][A-Z0-9]{2})", cue))


def reserved_se(cue):
    return bool(re.fullmatch(r"(?:9[A-Z0-9]|[A-Z][A-Z0-9]|9[0-9]{2,4})_[a-zA-Z0-9_-]{10}", cue))


def native_audio_paths(index, decode):
    """Read decoded native index names; fail closed on an unknown index shape."""
    try:
        rows = csv.reader(decode(index).splitlines())
        names = {row[4] for row in rows if len(row) > 4 and row[4].startswith("Audio/")}
    except (UnicodeError, csv.Error) as error:
        raise ValueError("unreadable BYO audio index") from error
    require(names, "BYO audio index required for collision check")
    return names


def compile_banner(codec, base, tiles, *, prepared=None):
    banner = "Banner/DownloadBanner"
    from layered_atlas import compile_routes

    class Provider:
        def names(self, route, data):
            return [s["name"] for _, tree, _ in codec.pages(codec.open(route, data))
                    for s in tree["mSprites"]]

        def render(self, route, sprites):
            return atlas(codec, base[route], tiles, prepared=prepared)

    provider = Provider()
    original = provider.names(banner, base[banner])
    anchor = digest(base[banner])
    entries, grants = [], []
    for key, image in tiles.items():
        pin = digest(image.tobytes()) if image is not None else digest(
            b"".join(prepared[1]) + str(key).encode())
        for stem in ("questboard_cap", "chaldea_category_"):
            name = stem + str(key)
            if name in original and stem == "chaldea_category_" and key in range(19002015, 19002027):
                grants.append((banner, name, "source", "gate"))
            entries.append((name, pin))
    layers = [
        dict(layer="base", id="source", routes={banner: [(n, anchor) for n in original]}),
        dict(layer="dlc", id="gate", routes={banner: entries}),
    ]
    return compile_routes(layers, grants, provider)[banner][1]


def atlas(codec, payload, tiles, *, prepared=None):
    env = codec.open("Banner/DownloadBanner", payload)
    pages = list(codec.pages(env))
    # Replace only owned names, even when a prior year tile lives on an earlier page.
    owned = {stem + str(key) for key in tiles if key in IDS
             for stem in ("questboard_cap", "chaldea_category_")}
    template = pages[-1][1]["mSprites"][0]
    for page, content, _ in pages:
        sprites = content["mSprites"]
        keep = [s for s in sprites if s["name"] not in owned]
        if len(keep) != len(sprites):
            content["mSprites"] = keep
            page.save_typetree(content)
    names = {s["name"] for _, tree, _ in pages for s in tree["mSprites"]}
    obj, tree, refs = pages[-1]
    textures = [ref.read() for ref in refs]
    require(len(textures) == 2, "expected color and mask")
    width, height = textures[0].m_Width, textures[0].m_Height
    columns = width // 462
    require(columns > 0, "narrow atlas")
    delta = 144 * ((len(tiles) + columns - 1) // columns)
    require(height + delta <= 8192, "atlas capacity exceeded")
    if prepared:
        manifest, planes = prepared
        require((width, delta) == (manifest["width"], manifest["height"]), "expected a 2048-wide atlas")
    else:
        from PIL import Image
        canvas = Image.new("RGBA", (width, delta))
    for i, (war, tile) in enumerate(sorted(tiles.items())):
        if prepared:
            x, y = manifest["slots"][str(war)]
        else:
            x, y = 6 + i % columns * 462, 5 + i // columns * 144
            canvas.paste(tile, (x, y))
        for stem in ("questboard_cap", "chaldea_category_"):
            name = stem + str(war)
            require(name not in names, "duplicate sprite " + name)
            row = dict.fromkeys(template, 0)
            row.update(name=name, x=x, y=y+height, width=450, height=134)
            tree["mSprites"].append(row)
    obj.save_typetree(tree)
    resource, = [s for s in env.file.files if s.endswith(".resS")]
    original = env.file.files[resource]
    stream = bytearray(original.bytes)
    if not prepared:
        planes = [codec.compress(plane.convert("RGBA"), 6, 90, 8)
                  for plane in (canvas.convert("RGB"), canvas.getchannel("A"))]
    for tex, blocks in zip(textures, planes):
        require((tex.m_TextureFormat, tex.m_Width, tex.m_Height) == (50, width, height),
                "unsupported atlas texture")
        ref = tex.m_StreamData
        blocks += stream[ref.offset:ref.offset+ref.size]
        ref.offset = len(stream)
        tex.m_Height += delta
        ref.size = tex.m_CompleteImageSize = len(blocks)
        stream.extend(blocks)
        tex.save()
    reader = codec.reader(bytes(stream))
    reader.flags = original.flags
    env.file.files[resource] = reader
    data = codec.pack("Banner/DownloadBanner", env)
    check = list(codec.pages(codec.open("Banner/DownloadBanner", data)))
    require([t["mSprites"] for _, t, _ in check] == [t["mSprites"] for _, t, _ in pages],
            "atlas verification")
    return data


def scripts(codec, base, additions):
    group = "ScriptActionEncrypt/01"
    listing = "ScriptActionEncrypt/ScriptFileList"
    env = codec.open(group, base[group])
    files = codec.open(listing, base[listing])
    file_list = codec.members(files)["ScriptFileList"].read()
    names = codec.read_list(file_list.m_Script).splitlines()
    bundle, = [o for o in env.objects if o.type.name == "AssetBundle"]
    tree = bundle.read_typetree()
    objects = bundle.assets_file.objects
    existing = codec.members(env)
    template = next(iter(existing.values()))
    container = tree["m_Container"]
    prefix = container[0][0].rsplit("/", 2)[0]
    for sid, text in sorted(additions.items()):
        require(sid + ".txt" not in names and sid not in existing, "script collision")
        member = copy.copy(template)
        member.path_id = max(objects) + 1
        require(member.path_id < 2**63, "object identity overflow")
        stage = member.read()
        stage.m_Name = sid
        stage.m_Script = codec.encode(sid, text)
        stage.save()
        objects[member.path_id] = member
        ptr = dict(m_FileID=0, m_PathID=member.path_id)
        preload = tree["m_PreloadTable"]
        container.append((f"{prefix}/{sid[:6]}/{sid}.txt",
                          dict(asset=ptr, preloadIndex=len(preload), preloadSize=1)))
        preload.append(ptr)
        names.append(sid + ".txt")
    container.sort(key=lambda pair: pair[0])
    bundle.save_typetree(tree)
    file_list.m_Script = codec.write_list("\n".join(names) + "\n")
    file_list.save()
    output = {group: codec.pack(group, env), listing: codec.pack(listing, files)}
    checked = codec.open(group, output[group])
    restored = codec.members(checked)
    actual = codec.members(codec.open(listing, output[listing]))["ScriptFileList"].read()
    require(codec.read_list(actual.m_Script).splitlines() == names, "script list mismatch")
    for sid, text in additions.items():
        require(codec.decode(sid, restored[sid].read().m_Script) == text, "script mismatch")
        require(f"{prefix}/{sid[:6]}/{sid}.txt" in checked.container, "container mismatch")
    return output


def add_final_scripts(ir, additions):
    """The final battle's phase-one epilogue shares the resumable prize script."""
    base = ir["native"]["script_base"]
    ids = {scene["id"]: f"{base+i:08}" for i, scene in enumerate(ir["scenes"])}
    for name, sid in ids.items():
        if name.startswith("final-"):
            prize = "prize-" + "-".join(name.split("-")[1:4])
            require(prize in ids and sid + "11" not in additions, "missing or duplicate finale")
            additions[sid + "11"] = additions[ids[prize] + "10"]


def media_key_file(story, fallback=None):
    """Resolve only a pack's audio key. Never inherit another pack's key."""
    module = Path(story).parent
    bases = [module]
    if module.parent.name == "dlc":
        bases.append(module.parent.parent)
    for base in bases:
        folder = base / "keys"
        if not folder.exists():
            continue
        require(folder.is_dir() and folder.resolve().is_relative_to(base.resolve()),
                "invalid key directory")
        path = folder / "hca-key.json"
        if path.exists():
            require(path.is_file() and path.resolve().is_relative_to(folder.resolve()),
                    "invalid media key path")
            return path
    return fallback


def build(codec, output, packs, banners, *, experimental_audio=False,
          hca_key_file=None, audio_codec="hca", acb_volume=1.0, bgm_gain_db=0.0,
          voice_template_count=None, gate_master=None, gate_font=None, gate_labels=None,
          gate_only=False):
    if gate_only:
        require(not (packs or banners or gate_master or gate_font or gate_labels or experimental_audio),
                "--gate-only cannot include chapters, packs or media")
    from story_sound import input_level
    input_level(1.0, bgm_gain_db)
    require(bgm_gain_db == 0 or audio_codec == "hca", "BGM attenuation requires HCA")
    if gate_only:
        from gate_texture import load
        prepared = load()
        tiles = dict.fromkeys(IDS)
    else:
        from PIL import Image
        tiles = originals()
        prepared = None
    additions, pins = {}, {}
    images, routes, sounds, voice_banks = {}, {}, {}, {}
    media = {}
    for root in packs:
        manifest = json.loads((root/"dlc.json").read_bytes())
        if not manifest["enabled"]:
            continue
        ir = json.loads((root/"story.json").read_bytes())
        if "native" not in ir:
            continue
        key = ir["pack_id"]
        require(key not in pins and ir["war_id"] not in tiles, "pack collision")
        hashes = manifest["sha256"]
        pins[key] = digest(json.dumps(hashes, sort_keys=True, separators=(",", ":")).encode())
        def local(name):
            path = (root/name).resolve(strict=True)
            require(path.is_relative_to(root.resolve()), "escaped pack")
            data = path.read_bytes()
            require(digest(data) == hashes[name], "modified pack " + name)
            return data
        local("story.json")
        seen = {}
        for scene in ir["scenes"]:
            for event in scene.get("timeline", []):
                op = event["op"]
                if op == "sound":
                    cue = event["cue"]
                    bgm = event["kind"] == "bgm"
                    require(reserved_bgm(cue) if bgm else reserved_se(cue), "reserved cue required")
                    sheet = cue if bgm else "SE_" + cue.split("_", 1)[0]
                    path = ("Audio/Bgm/" if bgm else "Audio/") + sheet + ".cpk.bytes"
                    item = (cue, sheet, local("assets/" + event["file"]),
                            input_level(event.get("input_gain", 1.0), bgm_gain_db if bgm else 0.0),
                            event.get("loop_start"), event.get("loop_end"))
                    source_key = media_key_file(root, hca_key_file) if audio_codec == "hca" else None
                    require(media.setdefault(path, source_key) == source_key, "mixed media keys in a bank")
                    require(sounds.setdefault(path, item) == item, "duplicate sound slot")
                if op == "voice":
                    cue, bank = event["cue"], event["bank"]
                    require(re.fullmatch(r"0_[BV][0-9]{3,5}", cue)
                            and isinstance(bank, int) and 100000 <= bank <= 999999,
                            "invalid voice cue")
                    require("file" in event, "native voice needs a source file")
                    sheet = ("Servants" if cue.startswith("0_B") else "ValVoice") + f"_{bank}"
                    path = f"Audio/{sheet}.cpk.bytes"
                    entry = (cue, local("assets/" + event["file"]),
                             input_level(event.get("input_gain", 1.0)))
                    source_key = media_key_file(root, hca_key_file) if audio_codec == "hca" else None
                    require(media.setdefault(path, source_key) == source_key, "mixed media keys in a bank")
                    bank_rows = voice_banks.setdefault(path, {})
                    require(bank_rows.setdefault(cue, entry) == entry,
                            "conflicting voice cue")
                if op not in ("back", "show"):
                    continue
                path = ("Back/back" if op == "back" else "CharaFigure/") + str(event["id"])
                if path in seen:
                    require(seen[path] == event["file"], "conflicting images")
                    continue
                require(path not in images, "image ID collision")
                seen[path] = event["file"]
                images[path] = local("assets/" + event["file"])
        import io
        source = banners.get(key) or io.BytesIO(local("assets/"+(ir["native"].get("banner") or "beacon.png")))
        with Image.open(source) as image:
            require((image.format, image.mode, image.size) == ("PNG", "RGBA", (450, 134)),
                    "expected RGBA 450x134 banner")
            tiles[ir["war_id"]] = image.copy()
        for name in hashes:
            match = re.fullmatch(r"avg/(019[0-9]{5}10)\.txt", name)
            if match:
                sid = match.group(1)
                require(sid not in additions, "duplicate script")
                additions[sid] = local(name)
        if key == "nameless-corridor":
            add_final_scripts(ir, additions)
    chapters = {}
    if gate_master:
        from kaleidoscope import compile_gate
        if gate_labels is None:
            gate_labels = LABELS
        chapters, scripts_by_id, art = compile_gate(codec, gate_master, gate_font, gate_labels)
        require(not (tiles.keys() & art.keys() or additions.keys() & scripts_by_id.keys()),
                "gate collision")
        tiles.update(art)
        additions.update(scripts_by_id)
    require((gate_only or additions) and tiles and banners.keys() <= pins.keys(), "check pack selection")
    require(not (sounds or voice_banks) or experimental_audio,
            "external audio is opt-in; use --experimental-audio for an isolated overlay")
    index = codec.index()
    if sounds or voice_banks:
        native = native_audio_paths(index, codec.read_list)
        native_hashes = {codec.name_hash(name) for name in native}
        for path in sounds.keys() | voice_banks.keys():
            require(path not in native and codec.name_hash(path) not in native_hashes,
                    "native audio collision: " + path)
    base = codec.bundles()
    result = {} if gate_only else scripts(codec, base, additions)
    banner = "Banner/DownloadBanner"
    result[banner] = compile_banner(codec, base, tiles, prepared=prepared)
    if sounds or voice_banks:
        from story_sound import load_hca_key, pack, pack_voices
        if audio_codec not in ("hca", "adx") or (audio_codec == "adx" and hca_key_file):
            raise ValueError("unsupported audio codec or key combination")
        for path, args in sounds.items():
            hca_key = load_hca_key(media[path]) if audio_codec == "hca" else None
            routes[path] = codec.name_hash(path)
            result[path] = pack(codec, *args[:3], hca_key=hca_key,
                                audio_codec=audio_codec, acb_volume=acb_volume,
                                input_gain=args[3], loop_start=args[4], loop_end=args[5])
        for path, cues in voice_banks.items():
            hca_key = load_hca_key(media[path])
            require(audio_codec == "hca" and hca_key is not None,
                    "multi-cue voices require encrypted HCA")
            sheet = path.removeprefix("Audio/").removesuffix(".cpk.bytes")
            routes[path] = codec.name_hash(path)
            result[path] = pack_voices(codec, sheet, list(cues.values()),
                                       hca_key=hca_key, acb_volume=acb_volume,
                                       template_count=voice_template_count)
    if images:
        from story_images import bundle
        for path, data in images.items():
            routes[path] = codec.name_hash(path)
            result[path] = bundle(codec, path, data)
    manifest = dict(gate_art=True, packs=pins, index=digest(index), additions=routes,
                    bundles={k: digest(data) for k, data in result.items()})
    if chapters:
        manifest["gate"] = chapters
        manifest["gate_labels"] = gate_labels
    output.parent.mkdir(parents=True, exist_ok=True)
    require(not output.exists(), "use a fresh output directory")
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        stage = Path(tmp)/"overlay"
        stage.mkdir()
        for name, data in result.items():
            suffix = "" if name.startswith("Audio/") else ".unity3d"
            (stage/(name.replace("/", "_")+suffix)).write_bytes(data)
        (stage/"overlay.json").write_text(json.dumps(manifest, sort_keys=True), "utf8")
        stage.rename(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("packs", nargs="*", type=Path)
    parser.add_argument("--banner", nargs=2, action="append", default=[], metavar=("PACK","PNG"))
    parser.add_argument("--experimental-audio", action="store_true",
                        help="allow external audio in an isolated overlay")
    parser.add_argument("--hca-key-file", type=Path,
                        help="local JSON BYO HCA key file; alternatively set LSG_BYO_HCA_KEY")
    parser.add_argument("--audio-codec", choices=("hca", "adx"), default="hca",
                        help="use HCA or the standard, keyless ADX v3 diagnostic codec")
    parser.add_argument("--acb-volume", type=float, default=1.0,
                        help="diagnostic ACB gain in (0, 1]; ADX may need a low value")
    parser.add_argument("--bgm-gain-db", type=float, default=0.0,
                        help="external HCA music attenuation in dB, -96 to 0 (default 0)")
    parser.add_argument("--voice-template-count", type=int,
                        help="pad scene voice banks to this provider template row count")
    parser.add_argument("--gate-only", action="store_true",
                        help="build just the menu atlas without a reader or DLC")
    parser.add_argument("--gate-master", type=Path)
    parser.add_argument("--gate-font", type=Path)
    parser.add_argument("--gate-labels", type=Path)
    args = parser.parse_args()
    if (args.gate_font or args.gate_labels) and not args.gate_master:
        parser.error("gate customization requires --gate-master")
    import story_resource_provider
    build(story_resource_provider, args.output, args.packs, dict(args.banner),
          experimental_audio=args.experimental_audio, hca_key_file=args.hca_key_file,
          audio_codec=args.audio_codec, acb_volume=args.acb_volume, bgm_gain_db=args.bgm_gain_db,
          voice_template_count=args.voice_template_count,
          gate_only=args.gate_only, gate_master=args.gate_master, gate_font=args.gate_font,
          gate_labels=json.loads(args.gate_labels.read_bytes()) if args.gate_labels else None)
