"""Create a private, disposable Android demo ZIP using the desktop gateway."""
import argparse
import json
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tempfile
import zipfile
from contextlib import closing


def create(server, openssl, output):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "sample"
        config = root / "config.toml"
        subprocess.run([server, "--init-synthetic", root], check=True)
        subprocess.run([server, config, "--check"], check=True)
        shutil.copyfile(root / "state/cache/generated-index.wire", root / "input/index.wire")
        with closing(sqlite3.connect(root / "input/routes.sqlite")) as db:
            db.executescript("""
                CREATE TABLE files(name TEXT PRIMARY KEY, overlay TEXT);
                CREATE TABLE aliases(name TEXT PRIMARY KEY, hash TEXT);
                INSERT INTO files VALUES ('sample.txt', 'sample.txt');
            """)
        text = config.read_text(encoding="utf-8")
        for old, new in [('micro = false', 'micro = true'),
                         ('overlays = []', 'overlays = ["input/assets"]'),
                         ('input/asset_index.tsv', 'input/routes.sqlite'),
                         ('http://localhost:8893', 'https://localhost:8893')]:
            if old not in text:
                raise ValueError("Unexpected desktop template: " + old)
            text = text.replace(old, new)
        config.write_text(text, encoding="utf-8")
        subprocess.run([openssl, "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                        "-days", "7", "-subj", "/CN=localhost", "-addext",
                        "subjectAltName=IP:127.0.0.1,DNS:localhost",
                        "-keyout", "key.pem", "-out", "cert.pem"], cwd=root, check=True)
        tls = dict(address="127.0.0.1", peers=["127.0.0.1"],
                   certificate="cert.pem", key="key.pem")
        (root / "private-tls.json").write_text(json.dumps(tls), encoding="utf-8")
        subprocess.run([server, config, "--check"], check=True)
        with zipfile.ZipFile(output, "x", zipfile.ZIP_DEFLATED) as z:
            for file in sorted(root.rglob("*")):
                if file.is_file() and file.relative_to(root).parts[0] != "state":
                    z.write(file, file.relative_to(root).as_posix())
    print("Private test profile, never distribute:", output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--server", type=Path, default=Path("target/release/lsg-server.exe"))
    parser.add_argument("--openssl", default="openssl")
    args = parser.parse_args()
    create(args.server.resolve(strict=True), args.openssl, args.output)
