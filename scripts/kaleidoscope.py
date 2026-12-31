"""Build a read-only story catalogue from a BYO runtime and its local script list."""
from collections import defaultdict
import re
import sqlite3


def inventory(names):
    scripts = defaultdict(list)
    for filename in names:
        if re.fullmatch(r"[0-9]{10,11}\.txt", filename):
            sid = filename[:-4]
            scripts[int(sid[:8])].append(sid)
    for group in scripts.values():
        group.sort(key=lambda sid: (int(sid[8:-1]), int(sid[-1])))
    return scripts


def sections(wars, spots, quests, names):
    parent = {w["id"]: w["parentWarId"] for w in wars}
    locations = {s["id"]: s["warId"] for s in spots}
    menus = {k for k, p in parent.items() if p == 999900 or 19002015 <= p <= 19002026}
    scripts = inventory(names)
    for q in sorted(quests, key=lambda row: (-row["priority"], row["id"])):
        war = locations.get(q["spotId"])
        if war not in menus:
            war = parent.get(war)
        if war not in menus:
            continue
        if parent[war] == 999900 and not 1_600_000_000 <= q["id"] < 1_700_000_000:
            continue  # Reset and admission controls
        source = q["scriptQuestId"] or q["id"]
        if source in scripts:
            yield war, q["id"], scripts[source]


def join(parts):
    """Keep each AVG's control flow local, continuing at its exit(s)."""
    # Chapter title sequences can disable skip for the rest of a joined AVG.
    parts = [p.replace(b"[skip false]", b"") for p in parts]
    if len(parts) == 1:
        return parts[0]
    output = []
    used = set()
    for i, part in enumerate(parts):
        body = part.removeprefix(b"\xef\xbb\xbf").strip()
        labels = set(re.findall(rb"\[label\s+([^\s\]]+)", body))
        for label in sorted(labels & used, key=len, reverse=True):
            # Only rename duplicate labels, and only in script commands.
            token = re.compile(rb"(?<=[ \t])" + re.escape(label) + rb"(?=[ \t\]])")
            body = re.sub(rb"\[[^\]\r\n]*\]", lambda command: token.sub(
                lambda m: b"kg%d_" % i + m[0], command[0]), body)
        used.update(labels)
        if i + 1 < len(parts):
            body = body.removesuffix(b"[end]").rstrip()
            if b"[end]" in body:
                body = body.replace(b"[end]", b"[branch kgNext%d]" % i)
                body += b"\n[label kgNext%d]" % i
        output.append(body)
    if not output[-1].endswith(b"[end]"):
        output.append(b"[end]")
    return b"\n".join(output) + b"\n"


def compile_gate(codec, master, font, labels):
    import msgpack
    from gate_art import tiles
    with sqlite3.connect(master.resolve().as_uri()+"?mode=ro&immutable=1", uri=True) as db:
        def table(name):
            data = db.execute("SELECT data FROM canonical WHERE name=? ORDER BY part", (name,))
            return msgpack.unpackb(b"".join(row[0] for row in data), strict_map_key=False)
        rows = list(sections(table("mstWar"), table("mstSpot"), table("mstQuest"),
                             codec.script_names()))
    if not rows:
        raise ValueError("no readable replay or historical quests")
    requested = {s for _, _, group in rows for s in group}
    texts = dict(codec.read_scripts(requested))
    if set(texts) != requested:
        raise ValueError("incomplete BYO script inventory")
    additions, chapters, ids = {}, defaultdict(list), {}
    for war, quest, group in rows:
        key = tuple(group)
        if key not in ids:
            script = 1_800_000 + len(ids)
            if script >= 1_900_000:
                raise ValueError("reader script space exhausted")
            ids[key] = script
            additions[f"{script:08}10"] = join([texts[s] for s in group])
        chapters[war].append((quest, ids[key]))
    return chapters, additions, tiles(font, labels)
