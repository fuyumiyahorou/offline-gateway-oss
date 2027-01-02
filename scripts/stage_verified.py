"""Validate an independently pinned file inventory and optionally stage a NEW tree."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import tempfile


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def unique(entries):
    result = {}
    for name, value in entries:
        if name in result:
            raise ValueError("duplicate entry")
        result[name] = value
    return result


def stage(source, pin, output=None):
    root = source.resolve(strict=True)
    index = root / "SHA256.json"
    if index.is_symlink() or digest(index) != pin:
        raise ValueError("unapproved inventory")
    inventory = json.loads(index.read_bytes(), object_pairs_hook=unique)
    if not isinstance(inventory, dict) or not inventory:
        raise ValueError("empty inventory")
    actual = {}
    for path in root.rglob("*"):
        if path.is_symlink() or getattr(path, "is_junction", lambda: False)():
            raise ValueError("linked entry")
        if path.is_file() and path != index:
            actual[path.relative_to(root).as_posix()] = path
    if inventory.keys() != actual.keys():
        raise ValueError("missing or unlisted files")
    if output is not None:
        output = output.absolute()
        if output.exists() or output.is_symlink() or output.resolve().is_relative_to(root):
            raise ValueError("expected a new directory outside source")
        output.parent.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=output.parent if output else None) as tmp:
        tree = Path(tmp) / "module"
        for name, path in actual.items():
            if output:
                target = tree / name
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, target)
                path = target
            if digest(path) != inventory[name]:
                raise ValueError("digest mismatch: " + name)
        if output:
            tree.rename(output)
    return len(actual)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("pin")
    parser.add_argument("--output", type=Path)
    print(stage(**vars(parser.parse_args())), "verified")
