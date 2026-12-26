"""Compile a bounded plaintext KAG graph without evaluating source code."""
import argparse
import hashlib
import json
import operator
from pathlib import Path
import re
import shlex
import tempfile

ENCODINGS = ("auto", "utf-8", "utf-16le", "shift-jis", "gbk")
KEY = r"(?:f|sf|tf)\.[A-Za-z_]\w*"
VALUE = r"(?:true|false|-?\d+)"
OPS = {"==": operator.eq, "!=": operator.ne, "<": operator.lt, ">": operator.gt,
       "<=": operator.le, ">=": operator.ge}


def decode(data, encoding):
    if encoding == "auto":
        if data.startswith(b"\xff\xfe") or data[1::2].count(0) > len(data)//8:
            encoding = "utf-16le"
        else:
            try:
                return data.decode("utf-8-sig")
            except UnicodeError:
                candidates = []
                for enc in ("shift-jis", "gbk"):
                    try:
                        candidates.append(data.decode(enc))
                    except UnicodeError:
                        pass
                if len(candidates) != 1:
                    raise ValueError("ambiguous input, specify --encoding")
                return candidates[0]
    return data.decode(encoding).removeprefix("\ufeff")


def value(raw):
    return raw == "true" if raw in ("true", "false") else int(raw)


def test(exp, flags):
    m = re.fullmatch(fr"(!?)({KEY})(?:\s*(==|!=|<=|>=|<|>)\s*({VALUE}))?", exp.strip())
    if not m:
        raise ValueError("unsupported condition")
    neg, name, op, rhs = m.groups()
    current = flags.get(name, 0)
    result = OPS[op](current, value(rhs)) if op else bool(current)
    return not result if neg else result


def assign(exp, flags):
    m = re.fullmatch(fr"({KEY})\s*(=|\+=|-=)\s*({VALUE});?", exp.strip())
    if not m:
        raise ValueError("unsupported assignment")
    key, op, rhs = m.groups()
    number = value(rhs)
    if op != "=":
        number = flags.get(key, 0) + (number if op == "+=" else -number)
    if not -(2**63) <= number < 2**63:
        raise ValueError("flag overflow")
    flags[key] = number


def tag(raw, macros):
    words = shlex.split(raw)
    name = words.pop(0).lower()
    rule = macros.get(name, name)
    if isinstance(rule, str):
        rule = {"op": rule}
    args = dict(rule.get("defaults", {}))
    for word in words:
        key, sep, val = word.partition("=")
        if not sep:
            raise ValueError("expected key=value")
        args[rule.get("args", {}).get(key, key)] = val
    if not isinstance(rule["op"], str) or rule["op"] in ("label", "text"):
        raise ValueError("invalid macro action")
    return rule["op"], args


def tokens(text, macros):
    for number, line in enumerate(text.splitlines(), 1):
        line = line.strip()
        if not line or line.startswith(";"):
            continue
        if line.startswith("*"):
            yield "label", {"name": line[1:].split("|", 1)[0].strip()}
        elif line.startswith("#"):
            yield "speaker", {"name": line[1:].strip()}
        elif line.startswith("@"):
            yield tag(line[1:], macros)
        else:
            while line:
                if line.startswith("["):
                    end = line.find("]")
                    if end < 0:
                        raise ValueError(f"unterminated tag on line {number}")
                    yield tag(line[1:end], macros)
                    line = line[end+1:]
                else:
                    text, _, tail = line.partition("[")
                    yield "text", {"text": text}
                    line = "[" + tail if _ else ""


def selected(block, flags):
    stack = []
    active = True
    for op, a in block:
        if op == "if":
            stack.append([active, False, False])
        if op in ("if", "elsif", "else"):
            if not stack or stack[-1][2]:
                raise ValueError("malformed conditional")
            parent, taken, _ = stack[-1]
            active = parent and not taken and (op == "else" or test(a["exp"], flags))
            stack[-1] = [parent, taken or active, op == "else"]
        elif op == "endif":
            if not stack:
                raise ValueError("unexpected endif")
            active = stack.pop()[0]
        elif active:
            yield op, a
    if stack:
        raise ValueError("missing endif")


def local(root, name):
    path = (root/name).resolve(strict=True)
    if not path.is_relative_to(root.resolve()) or not path.is_file():
        raise ValueError("path outside source")
    return path


class Importer:
    def __init__(self, source, opts):
        self.source = source
        self.opts = opts
        self.assets = {}
        self.images = {}
        self.blocks = {}
        self.fallthrough = {}
        self.states = {}
        self.pending = []
        self.hooks = self.config("hooks.json")
        macros = self.config("macro-map.json")
        for file in sorted(source.rglob("*.ks")):
            data = local(source, file.relative_to(source)).read_bytes()
            block = None
            for op, args in tokens(decode(data, opts.encoding), macros):
                if op == "label":
                    if block is not None:
                        self.fallthrough[label] = args["name"]
                    label = args["name"]
                    if not label or label in self.blocks:
                        raise ValueError(f"empty or duplicate label {label}")
                    block = []
                    self.blocks[label] = (file.relative_to(source).as_posix(), block)
                elif block is None:
                    raise ValueError(f"label required in {file.name}")
                else:
                    block.append((op, args))
        if not self.hooks.keys() <= self.blocks.keys():
            raise ValueError("unknown hook label")
        for hook in self.hooks.values():
            if set(hook) not in ({"battle_encounter"}, {"ending_id"},
                                 {"battle_encounter", "goto_scene"}):
                raise ValueError("expected one battle or ending hook")
            if "goto_scene" in hook:
                self.target({"target": hook["goto_scene"]})

    def config(self, name):
        if (self.source/name).exists():
            return json.loads(local(self.source, name).read_bytes())
        return {}

    def asset(self, name):
        path = local(self.source, name)
        if path.suffix.lower() not in (".png", ".jpg", ".jpeg", ".wav", ".mp3", ".ogg"):
            raise ValueError("invalid asset")
        ext = path.suffix.lower().replace(".jpeg", ".jpg")
        dest = "m" + hashlib.sha256(name.encode()).hexdigest()[:24] + ext
        self.assets[dest] = path
        return dest

    def event(self, op, a):
        if a.get("pos", "center") not in ("left", "center", "right"):
            raise ValueError("invalid position")
        if op == "image":
            op = "bg" if a.get("layer") == "base" else "ch"
        if op == "speaker":
            return dict(op="speaker", name=a["name"])
        if op in ("native_bgm", "native_se", "stop_native_bgm", "stop_native_se"):
            if set(a) != {"cue"} or not isinstance(a["cue"], str) or not re.fullmatch(
                    r"[A-Za-z0-9_-]{1,64}", a["cue"]):
                raise ValueError("expected a single native cue identifier")
            return dict(op=op, cue=a["cue"])
        if op == "stopbgm":
            if not re.fullmatch(r"BGM_EVENT_(?:9[0-9]{2,4}|[A-Z][A-Z0-9]{2})", a.get("cue", "")):
                raise ValueError("reserved stop cue required")
            return dict(op="stop_bgm", cue=a["cue"])
        if op in ("bgm", "se"):
            pattern = (r"BGM_EVENT_(?:9[0-9]{2,4}|[A-Z][A-Z0-9]{2})"
                       if op == "bgm" else r"(?:9[A-Z0-9]|[A-Z][A-Z0-9]|9[0-9]{2,4})_[a-zA-Z0-9_-]{10}")
            if not re.fullmatch(pattern, a["cue"]):
                raise ValueError("reserved audio cue required")
            file = self.asset(a["storage"])
            if not file.endswith((".wav", ".ogg", ".mp3")):
                raise ValueError("invalid audio format")
            return dict(op="sound", kind=op, file=file, cue=a["cue"])
        if op == "voice":
            if (set(a) - {"bank", "cue", "storage"}
                    or not re.fullmatch(r"[1-9][0-9]{5}", a.get("bank", ""))
                    or not re.fullmatch(r"0_[BV][0-9]{3,5}", a.get("cue", ""))):
                raise ValueError("invalid voice bank or cue")
            event = dict(op="voice", bank=int(a["bank"]), cue=a["cue"])
            if "storage" in a:
                file = self.asset(a["storage"])
                if not file.endswith((".wav", ".ogg", ".mp3")):
                    raise ValueError("invalid voice audio format")
                event["file"] = file
            return event
        if op == "hide" or (op == "ch" and a.get("visible") == "false"):
            return dict(op="hide", position=a.get("pos", "center"))
        if op not in ("bg", "ch"):
            raise ValueError(f"unsupported tag {op}")
        file = self.asset(a["storage"])
        base = 900000 if op == "bg" else 1700000000
        idx = self.images.setdefault((op, file), base+self.opts.media_offset+len(self.images))
        if op == "bg":
            if idx >= 1000000 or not file.endswith((".jpg", ".png")):
                raise ValueError("invalid background")
            return dict(op="back", file=file, id=idx)
        if not file.endswith(".png"):
            raise ValueError("figure must be a PNG")
        return dict(op="show", file=file, id=idx, position=a.get("pos", "center"))

    def target(self, a):
        label = a["target"].removeprefix("*")
        if label not in self.blocks:
            raise ValueError(f"unknown label {label}")
        if "storage" in a and self.blocks[label][0] != a["storage"]:
            raise ValueError("jump file mismatch")
        return label

    def execute(self, label, flags):
        pages, events, links = [], [], []
        text, link, jump = "", None, None
        def flush():
            nonlocal text
            if text.strip():
                pages.append(text.strip())
            text = ""
        for op, a in selected(self.blocks[label][1], flags):
            if op == "text":
                text += a["text"]
            elif op == "r":
                text += "\n"
            elif op in ("p", "cm", "er", "l"):
                flush()
            elif op == "eval":
                assign(a["exp"], flags)
            elif op == "jump":
                if "cond" not in a or test(a["cond"], flags):
                    jump = self.target(a)
                    break
            elif op == "link":
                flush()
                if link:
                    raise ValueError("nested link")
                link = self.target(a)
            elif op == "endlink":
                if not link or not text.strip():
                    raise ValueError("empty or unmatched link")
                links.append((text.strip(), link))
                link, text = None, ""
            elif op == "select":
                flush()
                links.append((a["text"], self.target(a)))
            elif op == "s":
                break
            else:
                flush()
                events.append(dict(at=len(pages), **self.event(op, a)))
        else:
            if not links:
                jump = self.fallthrough.get(label)
        flush()
        if link or (links and jump):
            raise ValueError("ambiguous exits")
        return pages, events, links, jump

    def intern(self, label, flags):
        # Specialize each reachable label by its exact incoming flag snapshot.
        # Fold control-only jumps into the previous transition.
        start = flags.copy()
        for _ in range(512):
            before = flags.copy()
            result = self.execute(label, flags)
            if any(result[:3]) or label in self.hooks or not result[3]:
                break
            label = result[3]
        else:
            raise ValueError("non-terminating control flow")
        identity = (label, json.dumps(before, sort_keys=True))
        if identity not in self.states:
            if len(self.pending) >= 2048:
                raise ValueError("unbounded graph or too many states")
            name = label if re.fullmatch("[a-zA-Z0-9_-]{1,64}", label) else "node"
            suffix = 0
            while name in self.states.values():
                suffix += 1
                name = f"node{len(self.pending)}_{suffix}"
            self.states[identity] = name
            self.pending.append((label, name, before, flags.copy(), result))
        return self.states[identity], {k:v for k,v in before.items() if type(start.get(k)) is not type(v) or start.get(k) != v}

    def graph(self):
        o = self.opts
        if not (1800000000 <= o.base <= 1899993800 and 1900000 <= o.script_base < 2000000
                and 0 <= o.media_offset < 100000 and re.fullmatch("[A-Za-z0-9_-]{1,64}", o.pack)
                and o.title.strip()):
            raise ValueError("invalid project ID, title or range")
        self.intern(o.entry, {})
        scenes = []
        for label, name, before, after, result in self.pending:
            i = len(scenes)
            pages, events, links, jump = result
            base = o.base + 10 + i*3
            scene = dict(id=name, spot_id=base, quest_id=base+1, script_id=base+2,
                         dialogue=pages, timeline=events, set_flags=after, require_flags=before if i else {})
            hook = self.hooks.get(label, {})
            if "ending_id" in hook:
                # An explicit ending replaces the outgoing edges of this block.
                scene["ending_id"] = hook["ending_id"]
                scenes.append(scene)
                continue
            if "battle_encounter" in hook:
                if "goto_scene" in hook:
                    jump, links = self.target({"target": hook["goto_scene"]}), []
                if links:
                    # Keep the decision in a separate quest after victory. Reserve
                    # the generated name so later labels cannot shadow it.
                    suffix = 0
                    decision = f"decision_{i}"
                    while decision in self.states.values():
                        suffix += 1
                        decision = f"decision_{i}_{suffix}"
                    self.states[(None, i)] = decision
                    scenes.append(dict(id=name, spot_id=base, quest_id=base+1,
                                       script_id=base+2, dialogue=[],
                                       require_flags=scene["require_flags"],
                                       battle_encounter=hook["battle_encounter"],
                                       goto_scene=decision))
                    scene.update(id=decision, spot_id=base+3, quest_id=base+4,
                                 script_id=base+5)
                else:
                    scene["battle_encounter"] = hook["battle_encounter"]
            if links:
                scene["choices"] = []
                for text, dest in links:
                    target, changes = self.intern(dest, after.copy())
                    scene["choices"].append(dict(label=text, goto_scene=target, set_flags=changes))
            elif jump:
                target, changes = self.intern(jump, after.copy())
                scene["goto_scene"] = target
                scene["set_flags"].update(changes)
            else:
                raise ValueError(f"missing exit or invalid hook at {label}")
            scenes.append(scene)
        story = dict(pack_id=o.pack, title=o.title, version="1.0", war_id=o.base,
                     native=dict(script_base=o.script_base), scenes=scenes)
        rewind = any(scene.get("choices") for scene in scenes)
        if len(scenes) > 2048 or o.script_base + len(scenes) + rewind > 2000000:
            raise ValueError("script range exhausted")
        if rewind:
            story["rewind_id"] = o.base+1
        return story

    def write(self, output):
        story = self.graph()
        if output.exists():
            raise ValueError("output already exists")
        output.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=output.parent) as temp:
            stage = Path(temp)/"ir"
            (stage/"assets").mkdir(parents=True)
            hashes = {}
            for dest, path in self.assets.items():
                data = path.read_bytes()
                hashes[dest] = hashlib.sha256(data).hexdigest()
                (stage/"assets"/dest).write_bytes(data)
            for name, obj in [("story", story), ("assets", hashes)]:
                (stage/(name+".json")).write_text(json.dumps(obj, ensure_ascii=False, indent=2), "utf8")
            stage.rename(output)


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("source", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--encoding", choices=ENCODINGS, default="auto")
    p.add_argument("--entry", default="start")
    p.add_argument("--pack", default="signal")
    p.add_argument("--title", default="Signal Station")
    p.add_argument("--base", type=int, default=1820000000)
    p.add_argument("--script-base", type=int, default=1900200)
    p.add_argument("--media-offset", type=int, default=10000)
    args = p.parse_args(argv)
    Importer(args.source.resolve(strict=True), args).write(args.output)


if __name__ == "__main__":
    main()
