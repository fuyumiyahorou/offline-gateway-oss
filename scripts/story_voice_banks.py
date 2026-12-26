"""Assign each scene's voice family a fresh bank and dense cue indices.

Run before story-dlc compilation. The input assets are copied unchanged;
only voice bank and cue identifiers in story.json are rewritten.
"""

import argparse
import copy
import json
from pathlib import Path
import re
import shutil


VOICE = re.compile(r"0_([BV])([0-9]{3,5})\Z")


def rebank(story, first_bank):
    if not 100000 <= first_bank <= 999999:
        raise ValueError("six-digit first bank required")
    result = copy.deepcopy(story)
    scenes = result.get("scenes")
    if not isinstance(scenes, list):
        raise ValueError("story scenes required")
    old_banks = {event.get("bank") for scene in scenes
                 for event in scene.get("timeline", []) if event.get("op") == "voice"}
    if first_bank in old_banks:
        raise ValueError("new bank collides with an input bank")
    next_bank = first_bank
    groups = []
    for scene in scenes:
        families = {}
        for event in scene.get("timeline", []):
            if event.get("op") != "voice":
                continue
            old = event.get("bank")
            match = VOICE.fullmatch(event.get("cue", ""))
            if not isinstance(old, int) or not 100000 <= old <= 999999 or not match:
                raise ValueError("invalid source voice")
            family = match.group(1)
            identity = (old, family)
            if identity not in families:
                if next_bank > 999999 or next_bank in old_banks:
                    raise ValueError("voice bank space exhausted or colliding")
                families[identity] = {"bank": next_bank, "cues": {}, "sources": {}}
                next_bank += 1
            group = families[identity]
            key = event["cue"]
            source = (event.get("file"), event.get("input_gain"))
            if key in group["sources"] and group["sources"][key] != source:
                raise ValueError("one source cue has conflicting audio")
            group["sources"][key] = source
            if key not in group["cues"]:
                index = len(group["cues"])
                if index > 99999:
                    raise ValueError("too many cues in one scene bank")
                group["cues"][key] = f"0_{family}{index:03d}"
            event["bank"] = group["bank"]
            event["cue"] = group["cues"][key]
        for (old, family), group in families.items():
            groups.append({"scene": scene.get("id"), "family": family,
                           "source_bank": old, "bank": group["bank"],
                           "cue_count": len(group["cues"])})
    return result, groups


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--first-bank", required=True, type=int)
    args = parser.parse_args(argv)
    source = args.source.resolve(strict=True)
    output = args.output.resolve()
    if output.exists() or output.is_relative_to(source) or source.is_relative_to(output):
        raise ValueError("use a fresh, separate output directory")
    story = json.loads((source / "story.json").read_text("utf8"))
    transformed, groups = rebank(story, args.first_bank)
    shutil.copytree(source, output)
    (output / "story.json").write_text(json.dumps(transformed, ensure_ascii=False, indent=2) + "\n", "utf8")
    (output / "voice-bank-audit.json").write_text(
        json.dumps(groups, ensure_ascii=False, indent=2) + "\n", "utf8")
    print(f"assigned {len(groups)} scene voice banks")


if __name__ == "__main__":
    main()
