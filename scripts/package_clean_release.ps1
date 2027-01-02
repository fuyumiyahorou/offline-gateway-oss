[CmdletBinding()]
param(
    [string]$Python = "python",
    [string]$Builder = "Local State Gateway contributors"
)
$ErrorActionPreference = "Stop"
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    @'
"""Collect original texts from the exact archives in the local Cargo cache."""
import hashlib
from pathlib import Path, PurePosixPath
import tarfile
import tomllib

PREFIX = "THIRD_PARTY_LICENSES/"
CHOICES = {
    "MIT/Apache-2.0": "MIT",
    "Unlicense/MIT": "MIT",
    "Apache-2.0 OR BSL-1.0": "Apache-2.0",
    "Apache-2.0 OR ISC OR MIT": "MIT",
    "MIT OR Apache-2.0 OR LGPL-2.1-or-later": "MIT",
    "Zlib": "Zlib",
    "bzip2-1.0.6": "bzip2-1.0.6",
    "BSD-3-Clause": "BSD-3-Clause",
    "MIT": "MIT",
    "MIT OR Apache-2.0": "MIT",
    "Apache-2.0 OR MIT": "MIT",
    "Unlicense OR MIT": "MIT",
    "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT": "MIT",
    "Apache-2.0": "Apache-2.0",
    "ISC": "ISC",
    "MIT AND BSD-3-Clause": "MIT AND BSD-3-Clause",
    "Apache-2.0 AND ISC": "Apache-2.0 AND ISC",
    "(MIT OR Apache-2.0) AND Unicode-3.0": "MIT AND Unicode-3.0",
}
SPECIAL = {
    "r-efi": {"AUTHORS"},
    "libsqlite3-sys": {"LICENSE"},
    "libbz2-rs-sys": {"LICENSE"},
    "subtle": {"LICENSE"},
    "ring": {"LICENSE", "LICENSE-other-bits", "LICENSE-BoringSSL",
             "third_party/fiat/LICENSE", "src/polyfill/once_cell/LICENSE-APACHE",
             "src/polyfill/once_cell/LICENSE-MIT"},
    "matchit": {"LICENSE", "LICENSE.httprouter"},
    "unicode-ident": {"LICENSE-UNICODE", "LICENSE-MIT"},
    "sync_wrapper": {"LICENSE"},
    "atomic-waker": {"LICENSE-THIRD-PARTY"},
}
MARKERS = {
    "Zlib": "this software is provided",
    "bzip2-1.0.6": "redistribution and use",
    "MIT": "permission is hereby granted",
    "Apache-2.0": "apache license",
    "ISC": "permission to use, copy, modify",
    "BSD-3-Clause": "neither the name",
    "Unicode-3.0": "unicode license v3",
}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def require(condition, message):
    if not condition:
        raise ValueError(message)


def collect(pkg, checksum, compiled):
    name, version = pkg["name"], pkg["version"]
    label = name + "-" + version
    src = Path(pkg["manifest_path"]).parent
    archive = src.parents[2] / "cache" / src.parent.name / (label + ".crate")
    require(sha(archive.read_bytes()) == checksum, "archive checksum mismatch: " + label)
    raw = {}
    with tarfile.open(archive, "r:gz") as crate:
        for item in crate:
            if not item.isfile():
                continue
            path = PurePosixPath(item.name).relative_to(label)
            require(".." not in path.parts and "\\" not in item.name, "unsafe cache path")
            if (name == "r-efi" and str(path) == "AUTHORS") or path.name.lower().startswith(("license", "copying", "notice", "copyright", "unlicense")):
                raw[str(path)] = crate.extractfile(item).read()
    require(SPECIAL.get(name, set()) <= raw.keys(), "missing supplemental text: " + label)
    expression = pkg["license"]
    require(expression in CHOICES, f"review license for {label}: {expression}")
    selected = CHOICES[expression]
    texts = []
    for path, data in raw.items():
        text = data.decode("utf-8")
        require(text.strip() and "\0" not in text, "invalid license: " + path)
        texts.append(" ".join(text.lower().split()))
    # This target-specific archive declares MIT but has no separate license.
    # It may never enter the distributed build without an upstream text.
    if name == "rsqlite-vfs" and version == "0.1.1" and not raw:
        require(not compiled, "missing license for active package: " + label)
        return selected, {}
    for term in selected.split(" AND "):
        require(any(MARKERS[term] in text for text in texts), f"{label}: missing {term} text")
    return selected, {PREFIX + label + "/" + path: data for path, data in raw.items()}


def normal_graph(filtered):
    """Follow normal edges for the host, stopping at procedural macros."""
    packages = {p["id"]: p for p in filtered["packages"]}
    nodes = {n["id"]: n for n in filtered["resolve"]["nodes"]}
    queue = [p["id"] for p in packages.values() if p["name"] == "lsg-server"]
    seen = set()
    while queue:
        key = queue.pop()
        if key in seen or any("proc-macro" in t["kind"] for t in packages[key]["targets"]):
            continue
        seen.add(key)
        for dep in nodes[key]["deps"]:
            if any(edge["kind"] is None for edge in dep["dep_kinds"]):
                queue.append(dep["pkg"])
    return seen


def inventory(metadata, filtered, built, sysroot):
    locked = tomllib.loads(Path("Cargo.lock").read_text(encoding="utf-8"))
    checksums = {(p["name"], p["version"]): p["checksum"]
                 for p in locked["package"] if "checksum" in p}
    normal = normal_graph(filtered)
    files, rows = {}, []
    notices = [
        "Local State Gateway | Third-party notices",
        "Includes crates from the full locked graph, including other platforms.",
        "Roles describe Cargo build evidence, not retained machine code.",
        "Where alternatives are offered, the selected terms are listed below.",
        "Other upstream texts are preserved for reference.",
        "For r-efi we select MIT only. References in the complete standard library",
        "record do not imply inclusion in this target. See the Cargo inventory below.",
        "The bundled database engine is supplied through libsqlite3-sys.",
        "ring includes BoringSSL notices in LICENSE-BoringSSL and ISC in LICENSE-other-bits.",
        "Rust standard library: MIT choice. See rust-library under THIRD_PARTY_LICENSES.",
        "",
    ]
    for pkg in metadata["packages"]:
        if pkg["id"] in metadata["workspace_members"]:
            continue
        name, version = pkg["name"], pkg["version"]
        checksum = checksums.pop((name, version))
        selected, texts = collect(pkg, checksum, pkg["id"] in built)
        role = "other-target-or-inactive"
        if pkg["id"] in built:
            role = "normal" if pkg["id"] in normal else "build-only"
        rows.append(dict(name=name, version=version, declared=pkg["license"],
                         selected=selected, archive_sha256=checksum, role=role,
                         license_files=sorted(texts)))
        if not texts:
            notices.append(f"{name} {version} is inactive. Metadata only. No code distributed.")
        files.update(texts)
        notices.extend([f"{name} {version} [{role}]",
                        f"Declared {pkg['license']} | Selected {selected}",
                        "Archive SHA-256 " + checksum, *sorted(texts), ""])
    require(not checksums, "incomplete lockfile coverage")
    require(built <= {pkg["id"] for pkg in metadata["packages"]}, "unknown build artifact")
    std = sysroot / "share/doc/rust"
    for path in ("COPYRIGHT-library.html", "licenses/MIT.txt", "licenses/Apache-2.0.txt"):
        files[PREFIX + "rust-library/" + path] = (std / path).read_bytes()
    files["THIRD_PARTY_NOTICES.txt"] = "\n".join(notices).encode()
    return files, rows

"""Build a clean, bounded release from a committed checkout."""
import argparse
import datetime
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import zipfile

ROOT = Path.cwd()
SAMPLE = "config.example.toml"
BINARY = "lsg-server.exe" if os.name == "nt" else "lsg-server"
DOCUMENTS = [SAMPLE, "README.md", "config.unified.example.toml", "Start-BYO.cmd",
             "docs/UNIFIED-LAYOUT.zh-CN.md", "scripts/layered_atlas.py", "labels.example.json", "LICENSE", "COMPATIBILITY-AND-NON-AFFILIATION.md",
             "BYO-SETUP.md", "BYO-SETUP.zh-CN.md", "docs/STORY-DLC-SPEC.md", "docs/CORRIDOR.md",
             "scripts/corridor.py", "assets/corridor.png",
             "scripts/story_overlay.py", "scripts/story_sound.py", "scripts/story_images.py",
             "scripts/kaleidoscope.py", "scripts/gate_art.py", "assets/gate/sha256.json",
             "scripts/gate_texture.py", "assets/gate/menu.astc", "assets/gate/menu.json",
             "android/Sync-Assets.ps1", "android/Sync-Assets.cmd"]
GATE = {f"assets/gate/{key}.png" for key in
        (*range(17500000, 17500006), *range(17500012, 17500024), *range(19002015, 19002027))}
MANIFEST = "RELEASE-MANIFEST.json"


def run(*cmd):
    return subprocess.check_output(cmd, encoding="utf-8").strip()


def source():
    require(not run("git", "status", "--porcelain", "--untracked-files=all"), "dirty checkout")
    commit = run("git", "rev-parse", "HEAD")
    paths = run("git", "ls-tree", "-rz", "--name-only", commit).rstrip("\0").split("\0")
    require(GATE.union(DOCUMENTS) <= set(paths), "missing release inputs")
    hashes = json.loads(Path("assets/gate/sha256.json").read_bytes())
    require(set(hashes) == {Path(p).name for p in GATE} and all(
        sha(Path(p).read_bytes()) == hashes[Path(p).name] for p in GATE), "gate art digest mismatch")
    require(sha(Path("assets/corridor.png").read_bytes()) ==
            "315fdadec6a037a6210fe823ec8898e8dbe276a60d645e505efd62710dd81d01", "corridor banner digest mismatch")
    menu = json.loads(Path("assets/gate/menu.json").read_bytes())
    require(menu["originals"] == hashes and
            sha(Path("assets/gate/menu.astc").read_bytes()) == menu["sha256"], "stale gate texture")
    for path in paths:
        require(Path(path).is_file() and not Path(path).is_symlink()
                and (path in GATE or path in {"Start-BYO.cmd", "assets/corridor.png", "assets/gate/menu.astc", "android/AndroidManifest.xml", "android/Main.java", "android/Host.java",
                              "android/AssetSync.java", "android/Sync-Assets.cmd",
                              "scripts/hca/Encoder.csproj", "scripts/hca/Program.cs",
                              "crates/lsg-server/src/business/battle_runtime/phases.rules",
                              "crates/lsg-server/src/business/battle_runtime/profiles.rules",
                              "examples/signal/routes.ks", "examples/signal/start.ks"}
                     or Path(path).suffix in {"", ".toml", ".rs", ".md", ".lock",
                                          ".html", ".css", ".json", ".py", ".ps1"}),
                "unreviewed source path: " + path)
    return commit, paths


def gate(gates, name, *args):
    start = time.perf_counter()
    result = subprocess.run(args, capture_output=True, timeout=900)
    log = result.stdout + result.stderr
    duration = round(time.perf_counter() - start, 3)
    logdir = ROOT / "target" / "release-logs"
    logdir.mkdir(parents=True, exist_ok=True)
    (logdir / (name + ".log")).write_bytes(log)
    if result.returncode:
        print(log.decode("utf-8", "replace"), file=sys.stderr)
        raise SystemExit(f"{name} failed")
    entry = dict(check=name, result="pass", seconds=duration, log_sha256=sha(log))
    if name == "tests":
        entry["passed"] = sum(map(int, re.findall(rb"test result: ok\. (\d+) passed", log)))
        require(entry["passed"] > 0 and not re.search(rb"\b[1-9]\d* ignored", log), "empty or ignored suite")
        for case in ["signed_pity_mission_gift_and_shop", "signed_battle_setup_restart_and_encrypted_victory",
                     "synthetic_pair_restore_protects_newer_revision",
                     "private_staging_uses_configured_mount_and_fresh_audit"]:
            require(case.encode() + b" ... ok" in log, "missing gate: " + case)
    gates.append(entry)
    print(f"PASS {name} {duration:.3f}s", flush=True)
    return result.stdout


def build():
    gates = []
    os.environ.update(CARGO_NET_OFFLINE="true", RUSTUP_NO_UPDATE_CHECK="1",
                      CARGO_TARGET_DIR=str(ROOT / "target"))
    sysroot = Path(run("rustc", "--print", "sysroot"))
    host = re.search(r"host: (\S+)", run("rustc", "-vV"))[1]
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
    os.environ["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(
        f"--remap-path-prefix={base}={label}" for base, label in
        [(ROOT, "."), (cargo_home, "cargo"), (sysroot, "rust")])
    meta = ["cargo", "metadata", "--offline", "--locked", "--format-version", "1"]
    full = json.loads(run(*meta))
    filtered = json.loads(run(*meta, "--filter-platform", host))
    gate(gates, "format", "cargo", "fmt", "--check")
    gate(gates, "clippy", "cargo", "clippy", "--all-targets", "--", "-D", "warnings")
    audit = ["--features", "lsg-server/runtime-audit"] if os.getenv("GATE_AUDIT_DB") else []
    gate(gates, "tests", "cargo", "test", "--workspace", "--release", *audit)
    output = gate(gates, "build", "cargo", "build", "--offline", "--locked", "--release",
                  "--bin", "lsg-server", "--message-format=json-render-diagnostics")
    artifacts = [json.loads(line) for line in output.splitlines()]
    compiled = {a["package_id"] for a in artifacts if a["reason"] == "compiler-artifact"}
    executables = [Path(a["executable"]) for a in artifacts
                   if a.get("executable") and a["target"]["name"] == "lsg-server"]
    require(len(executables) == 1 and executables[0].name == BINARY, "unexpected executable")
    files, rows = inventory(full, filtered, compiled, sysroot)
    files[BINARY] = executables[0].read_bytes()
    for name in DOCUMENTS + sorted(GATE):
        files[name] = Path(name).read_bytes()
    for base in (ROOT, cargo_home, Path.home()):
        for encoding in ("utf-8", "utf-16le"):
            require(str(base).lower().encode(encoding) not in files[BINARY].lower(),
                    "absolute path in executable")
    return files, rows, gates, host


def package(builder):
    require(re.fullmatch(r"[\w .-]{1,80}", builder), "use a public builder name")
    commit, paths = source()
    files, rows, gates, host = build()
    require(source() == (commit, paths), "source changed during build")
    dist = ROOT / "dist"
    dist.mkdir(exist_ok=True)
    dest = dist / f"local-state-gateway-{commit[:12]}-{host}.zip"
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp:
        work = Path(tmp)
        for name in (BINARY, SAMPLE):
            (work / name).write_bytes(files[name])
        (work / BINARY).chmod(0o755)
        gate(gates, "loopback", sys.executable, "-I", "-B", "scripts/smoke.py",
             str(work / BINARY), str(work / SAMPLE))
        manifest = dict(commit=commit, builder=builder, platform=host, rustc=run("rustc", "-V"),
                        cargo=run("cargo", "-V"), source_paths=paths, crates=rows,
                        built_utc=datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
                        gates=gates, sha256={k: sha(v) for k, v in sorted(files.items())})
        files[MANIFEST] = (json.dumps(manifest, indent=2, sort_keys=True) + "\n").encode()
        temp = work / "release.zip"
        with zipfile.ZipFile(temp, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
            archive.write(work / BINARY, BINARY)
            for path in sorted(files.keys() - {BINARY}):
                archive.writestr(path, files[path])
        with zipfile.ZipFile(temp) as archive:
            require(sorted(archive.namelist()) == sorted(files), "unexpected archive contents")
            for path, expected in files.items():
                require(archive.read(path) == expected, "archive mismatch: " + path)
        temp.replace(dest)
    print(dest.name, sha(dest.read_bytes()))


if __name__ == "__main__":
    os.chdir(ROOT)
    parser = argparse.ArgumentParser()
    parser.add_argument("--builder", required=True)
    package(parser.parse_args().builder)

'@ | & $Python -I -B -X utf8 - --builder $Builder
    if ($LASTEXITCODE -ne 0) { throw "Offline packaging failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
}
