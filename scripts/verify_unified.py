"""Exercise a disposable short-form installation. Requires an already dependent test slot."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import contextlib


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def inspect(exe, root, reject=False):
    result = subprocess.run([exe, "--root", root, "--check-layout"],
                            capture_output=True, encoding="utf-8", timeout=900, check=False)
    if reject:
        if result.returncode == 0 or "save requires its original story expansion" not in result.stderr:
            raise RuntimeError("missing dependency guard")
        return
    result.check_returncode()
    return json.loads(result.stdout.splitlines()[-1])


@contextlib.contextmanager
def detached(path):
    if path.is_symlink() or path.resolve() != path or not path.is_dir():
        raise ValueError("expected a local test directory")
    parked = path.with_name(".verify-" + path.name)
    if parked.exists():
        raise FileExistsError(parked)
    path.rename(parked)
    try:
        yield
    finally:
        parked.rename(path)


def verify(exe, sandbox, master):
    root = sandbox.resolve(strict=True)
    if not (root / ".disposable-test").is_file() or master.resolve().is_relative_to(root):
        raise ValueError("requires a disposable sandbox and an external read-only master")
    before = digest(master)
    empty = root / "patchcase"
    with detached(empty / "data/patches"):
        clean = inspect(exe, empty)
        assert not clean["patches"] and not clean["story"]
    patched = inspect(exe, empty)
    assert patched["patches"] and patched["patch_pin"] and patched["asset_routes"]
    with detached(empty / "data/patches"):
        assert inspect(exe, empty) == clean
    print("clean / ordered patches / rollback", patched["patches"], flush=True)
    full = root / "case"

    def slots():
        return {p: digest(p) for p in (full / "saves").glob("*/*.sqlite")}

    original = slots()
    assert original
    with detached(full / "data/dlc"):
        inspect(exe, full, reject=True)
    report = inspect(exe, full)
    key = report["expansion"]["key"]
    assert key[0] in report["story"] and key[2] in report["pools"] and report["native"]
    assert slots() == original and digest(master) == before
    print(json.dumps(report, ensure_ascii=False))
    print("dependency guard, remount, unchanged slots and master", before)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("run without optimization")
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ("exe", "sandbox", "master"):
        parser.add_argument(field, type=Path)
    verify(**vars(parser.parse_args()))
