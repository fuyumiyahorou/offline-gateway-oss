"""Resolve replay menu sprites in user-supplied atlas metadata, without changing pixels."""
import argparse
import json
from pathlib import Path


def index_rows(rows):
    result = {}
    for row in rows:
        key = row["id"]
        if type(key) is not int or key <= 0 or key in result:
            raise ValueError(f"invalid or duplicate chapter {key}")
        result[key] = row
    return result


def repair(wars, pages, root, offset, overrides):
    """Return new sprite lists. Keep each alias on the source texture page."""
    chapters = index_rows(wars)
    if root not in chapters or offset <= 0:
        raise ValueError("missing replay root or invalid chapter offset")
    children = [r for r in wars if r.get("parentWarId") == root]
    if not children:
        raise ValueError("empty replay menu")
    targets = [chapters[root], *children]
    if set(overrides) - {str(r["id"]) for r in targets}:
        raise ValueError("unknown replay override")
    sprites = {}
    output = [list(page) for page in pages]
    for page, rows in enumerate(pages):
        for row in rows:
            name = row["name"]
            if name in sprites:
                raise ValueError(f"ambiguous sprite {name}")
            sprites[name] = (page, row)
    pending = {}
    for row in targets:
        key, banner = row["id"], row["bannerId"]
        if type(banner) is not int or banner <= 0:
            raise ValueError(f"invalid banner for {key}")
        source = overrides.get(str(key))
        if source is None:
            original = chapters.get(key - offset, {}) if key != root else {}
            source = f"questboard_cap{original.get('bannerId', 0)}"
            if not original.get("bannerId"):
                raise ValueError(f"provide a local sprite for {key}")
        if source not in sprites:
            raise ValueError(f"missing {source} for {key}, provide an override")
        page, rect = sprites[source]
        if rect["width"] <= 0 or rect["height"] <= 0:
            raise ValueError(f"empty sprite {source}")
        for name in (f"chaldea_category_{banner}", f"questboard_cap{banner}"):
            alias = (page, dict(rect, name=name))
            existing = sprites.get(name, pending.get(name))
            if existing is None:
                pending[name] = alias
            elif existing != alias:
                raise ValueError(f"conflicting sprite {name}")
    for page, row in pending.values():
        output[page].append(row)
    return output


def restore_root(wars, pages, root, source):
    """Rebind only the two root aliases to an existing user-supplied sprite."""
    chapters = index_rows(wars)
    banner = chapters[root]["bannerId"]
    if not source or type(banner) is not int or banner <= 0 or any(
        w.get("parentWarId") == root and w.get("bannerId") == banner for w in wars
    ):
        raise ValueError("invalid or shared root banner")
    names = (f"chaldea_category_{banner}", f"questboard_cap{banner}")
    matches = [(i, s) for i, page in enumerate(pages) for s in page if s["name"] == source]
    if len(matches) != 1 or source in names:
        raise ValueError("provide one distinct root source sprite")
    page, rect = matches[0]
    if rect["width"] <= 0 or rect["height"] <= 0:
        raise ValueError("empty root sprite")
    result = [[s for s in rows if s["name"] not in names] for rows in pages]
    result[page].extend(dict(rect, name=name) for name in names)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--restore-root", metavar="SPRITE")
    args = parser.parse_args()
    data = json.loads(args.manifest.read_text(encoding="utf-8-sig"))
    if args.restore_root:
        result = restore_root(data["wars"], data["pages"], data["root"], args.restore_root)
    else:
        result = repair(data["wars"], data["pages"], data["root"], data["offset"], data["overrides"])
    with args.output.open("x", encoding="utf-8") as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2)


if __name__ == "__main__":
    main()
