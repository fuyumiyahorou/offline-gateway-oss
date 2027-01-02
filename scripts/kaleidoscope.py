"""Build a read-only story catalogue from a BYO runtime and its local script list."""
from collections import defaultdict
from contextlib import closing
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
    # A reader must never enter the account setup form, even when skipping.
    parts = [p.replace(b"[skip false]", b"").replace(b"[input name]", b"") for p in parts]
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


RACES = {80064: 94015019, 80065: 94015401}


def race_teams(events, active, quests):
    """One result script per team. Rounds and finish positions reuse the list."""
    for event, first in RACES.items():
        war = 19_100_000 + event
        if war not in active:
            continue
        rows = [r for r in events if r["eventId"] == event and r["playType"] == 1]
        if not rows:
            continue
        ids = rows[0]["scriptIds"]
        rounds = {(event * 100 + n, rank) for n in range(1, 5) for rank in range(1, 7)}
        if (len(ids) != 6 or len(set(ids)) != 6 or not all(ids)
                or any(r["scriptIds"] != ids for r in rows)
                or len(rows) != len(rounds)
                or {(r["targetId"], r["args"]) for r in rows} != rounds):
            raise ValueError("inconsistent race results")
        for team, sid in enumerate(ids, 1):
            support = quests.get(first + 3 * (team - 1), "")
            match = re.match(r"为(.+?队)", support)
            yield war, team, str(sid), match[1] if match else f"Team {team}"


def race_variant(data, choice):
    """Resolve rank and random voice dispatch only. Keep effects and tap-skip paths."""
    ranks = re.compile(rb"\[branch (\S+) PM4 1\]")
    random = re.compile(rb"\[flagRandom (\S+) 1 3\]")
    variables = random.findall(data)
    if choice not in range(4) or len(ranks.findall(data)) != 2 or len(variables) != 1:
        raise ValueError("unknown race script")
    voice = re.compile(rb"\[branch (\S+) " + re.escape(variables[0]) + rb" ([123])\]")
    if sorted(n for _, n in voice.findall(data)) != [b"1", b"2", b"3"]:
        raise ValueError("incomplete race choices")
    for label, *_ in voice.findall(data) + [(x,) for x in ranks.findall(data)]:
        if data.count(b"[label " + label + b"]") != 1:
            raise ValueError("missing or ambiguous race label")
    data = ranks.sub(rb"[branch \1]" if choice else b"", data)
    data = random.sub(b"", data)
    return voice.sub(lambda m: b"[branch " + m[1] + b"]" if int(m[2]) == choice else b"", data)


def compile_gate(codec, master, font, labels):
    import msgpack
    from gate_art import validate_labels
    validate_labels(labels)
    with closing(sqlite3.connect(master.resolve().as_uri()+"?mode=ro&immutable=1", uri=True)) as db:
        def table(name):
            data = db.execute("SELECT data FROM canonical WHERE name=? ORDER BY part", (name,))
            return msgpack.unpackb(b"".join(row[0] for row in data), strict_map_key=False)
        quests = table("mstQuest")
        rows = list(sections(table("mstWar"), table("mstSpot"), quests, codec.script_names()))
        teams = list(race_teams(table("mstEventScript"), {w for w, _, _ in rows},
                                {q["id"]: q["name"] for q in quests}))
    if not rows:
        raise ValueError("no readable replay or historical quests")
    requested = {s for _, _, group in rows for s in group}
    requested.update(sid for _, _, sid, _ in teams)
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
    # Allocate after regular sections so their script IDs remain stable.
    for war, team, sid, name in teams:
        for choice in (1, 2, 3, 0):
            script = 1_800_000 + len(additions)
            if script >= 1_900_000:
                raise ValueError("reader script space exhausted")
            additions[f"{script:08}10"] = race_variant(texts[sid], choice)
            suffix = f"首名 {choice}" if choice else "非首名"
            chapters[war].append(dict(team=team, variant=choice, script=script,
                                      title=f"{name} · {suffix}"))
    return chapters, additions, {}
