"""Exercise the packaged executable in disposable directories on IPv4 loopback."""
import base64
import contextlib
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import time
import urllib.parse


def call(port, path, fields=None, token=None, context=None, host="127.0.0.1"):
    connection = (http.client.HTTPSConnection(host, port, timeout=10, context=context)
                  if context else http.client.HTTPConnection(host, port, timeout=10))
    with contextlib.closing(connection):
        headers = {}
        data = None
        if fields is not None:
            if token:
                headers = {"Content-Type": "application/json", "Authorization": "Bearer " + token}
                data = json.dumps(fields)
            else:
                data = urllib.parse.urlencode(fields)
                headers["Content-Type"] = "application/x-www-form-urlencoded"
        connection.request("GET" if data is None else "POST", path, data, headers)
        response = connection.getresponse()
        body = response.read()
        if response.status != 200:
            raise RuntimeError(f"{path} returned {response.status}")
        return body


def main(executable, example):
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("LSG_")}
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        profile = folder / "sample"
        config = profile / "config.toml"

        def run(*args, success=True):
            result = subprocess.run([executable, *args], cwd=folder, env=env, timeout=45,
                                    capture_output=True, text=True, encoding="utf-8", errors="replace")
            if (result.returncode == 0) != success:
                raise RuntimeError(f"unexpected exit {result.returncode}: {result.stderr}")

        run("--init-synthetic", profile)
        run("--init-synthetic", profile, success=False)
        text = config.read_text(encoding="utf-8")
        assert 'runtime_pack = "input"' in text
        assert (profile / "input/runtime_master.sqlite").is_file()
        # Only packed records are available to the following processes.
        (profile / "input/master.msgpack").rename(folder / "source.msgpack")
        assert 'key_file = "input/master.hex"' in example.read_text(encoding="utf-8")
        run(config, "--check")
        config.write_text(text.replace("key_file =", "# key_file ="), encoding="utf-8")
        run(config, "--check", success=False)
        env["LSG_CODEC_MASTER_KEY"] = "invalid"
        run(config, "--check", success=False)
        env["LSG_CODEC_MASTER_KEY"] = (profile / "input/master.hex").read_text()
        run(config, "--check")
        env.pop("LSG_CODEC_MASTER_KEY")
        material = (profile / "input/material.hex").read_text()
        master = (profile / "input/master.hex").read_text()
        inline = text.replace('key_file = "input/master.hex"', f'codec_master_key = "{master}"')
        inline = inline.replace('material_file = "input/material.hex"', f'codec_material_hex = "{material}"')
        config.write_text(inline, encoding="utf-8")
        run(config, "--check")
        env["LSG_CODEC_MATERIAL_HEX"] = "00"
        run(config, "--check", success=False)
        env.pop("LSG_CODEC_MATERIAL_HEX")
        mismatch = text.replace('economy = "原版"', 'economy = "懒狗"')
        assert mismatch != text, "synthetic profile did not switch economy"
        config.write_text(mismatch, encoding="utf-8")
        run(config, "--check", success=False)
        config.write_text(text, encoding="utf-8")
        (profile / "input/windows.json").write_text("[[1,1,10],[1,1,20]]")
        run(config, "--check", success=False)
        (profile / "input/windows.json").write_text("[]")
        mapping = profile / "input/asset_index.tsv"
        original = mapping.read_bytes()
        mapping.write_bytes(original.replace(b"	sample.txt", b"	../master.hex"))
        run(config, "--check", success=False)
        mapping.write_bytes(original)
        run(config, "--check")

        openssl = shutil.which("openssl")
        if not openssl and os.name == "nt":
            openssl = str(Path(os.environ["ProgramFiles"]) / "Git/usr/bin/openssl.exe")
        if not openssl or not Path(openssl).exists():
            raise RuntimeError("OpenSSL is required for the temporary TLS test")
        subprocess.run([openssl, "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                        "-keyout", "local.key", "-out", "local.pem", "-days", "1",
                        "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1,DNS:localhost"],
                       cwd=profile, check=True, capture_output=True, timeout=30)
        peer = "127.0.0.1"
        tls_file = profile / "private-tls.json"
        tls_file.write_text(json.dumps(dict(address=peer, peers=[peer], certificate="local.pem",
                                            key="local.key")), encoding="utf-8")
        with contextlib.ExitStack() as stack:
            sockets = [stack.enter_context(socket.socket()) for _ in range(3)]
            for s in sockets:
                s.bind((peer, 0))
            api, panel, tls = [s.getsockname()[1] for s in sockets]
        config.write_text(text.replace("http://localhost:8893", f"https://localhost:{tls}")
                          .replace("game_port = 8893", f"game_port = {api}")
                          .replace("companion_port = 8894", f"companion_port = {panel}")
                          .replace("# tls_port = 8895", f"tls_port = {tls}"), encoding="utf-8")
        token = secrets.token_hex(32)
        (profile / "admin.key").write_text(token)
        (profile / "input/windows.json").write_text("[[1,1,42]]")
        run(config, "--check")
        context = ssl.create_default_context(cafile=str(profile / "local.pem"))
        proc = subprocess.Popen([executable, config], cwd=folder, env=env, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT)
        try:
            until = time.monotonic() + 20
            while True:
                if proc.poll() is not None:
                    raise RuntimeError(proc.stdout.read().decode("utf-8", "replace"))
                try:
                    status = json.loads(call(api, "/healthz"))
                    break
                except OSError:
                    if time.monotonic() > until:
                        raise
                    time.sleep(0.05)
            assert status["business_ready"]
            assert json.loads(call(tls, "/healthz", context=context)) == status
            assert call(api, "/AssetStorages/Android/sample.txt") == b"Local sample\n"
            assert call(api, "/AssetStorages/Android/AssetStorage.txt")
            assert "离线公告".encode() in call(api, f"/webview/https://localhost:{tls}/")
            for slug, words in {
                "disclaimer": ["开源净室", "BYO"],
                "changes": ["万华镜之门", "无记名回廊", "2.142.1 / 508"],
                "benefits": ["原版", "懒狗", "超懒狗", "10%", "110 抽", "50%", "40%", "30 石", "60 石"],
            }.items():
                body = call(api, "/offline-info/" + slug).decode()
                assert all(word in body for word in ["v1.0.0", *words])
            assert b"Companion" in call(panel, "/")
            session = json.loads(call(panel, "/api", {"action": "login"}, token))["session"]
            assert json.loads(call(panel, "/api", {"action": "status"}, session))["mode"] == "canonical"
            assert json.loads(call(api, "/gamedata/top"))["response"][0]["success"]["master"]
            identity = json.loads(call(api, "/account/regist", {"idempotencyKey": "sample"}))["response"][0]["success"]
            fields = {"userId": identity["userId"], "authKey": identity["authKey"],
                      "idempotencyKey": "sample-read"}
            message = "&".join(k + "=" + fields[k] for k in sorted(fields)) + ":" + identity["secretKey"]
            fields["authCode"] = base64.b64encode(hashlib.sha1(message.encode()).digest()).decode()
            reply = json.loads(call(tls, "/present/list", fields, context=context))
            # List reads carry the state in the cache without a response command.
            assert reply["response"] == [] and reply["cache"]["serverTime"] > 0
            assert str(reply["cache"]["replaced"]["userGame"][0]["userId"]) == identity["userId"]
            call(panel, "/api", {"action": "logout"}, session)
        finally:
            proc.terminate()
            proc.wait(timeout=10)
        run(config, "--check")
    print("PASS synthetic pack, key sources, HTTP, TLS, TSV, master, registration, signed read, panel, restart")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("enable assertions")
    main(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
