"""Offline shared atlas compiler. The data provider owns codecs and artwork."""
from hashlib import sha256
import json

ORDER = ("base", "patches", "mods", "dlc")
ROUTES = ("Banner/DownloadBanner", "SummonBanners/DownloadSummonBanner")


def plan(layers, grants=()):
    """Grants are (route, sprite, previous owner, next owner), supplied by the builder."""
    allowed = set(grants)
    used = set()
    result = {}
    owners = set()
    for layer in sorted(layers, key=lambda x: ORDER.index(x["layer"])):
        owner = layer["id"]
        if not owner or owner in owners:
            raise ValueError("duplicate layer")
        owners.add(owner)
        for route, entries in layer["routes"].items():
            if route not in ROUTES or (route not in result and layer["layer"] != "base"):
                raise ValueError("missing or unknown base route")
            target = result.setdefault(route, {})
            for name, digest in entries:
                if not name or len(digest) != 64 or bytes.fromhex(digest).hex() != digest:
                    raise ValueError("invalid sprite")
                if name in target:
                    prev = target[name][0]
                    grant = (route, name, prev, owner)
                    if prev == owner or grant not in allowed or grant in used:
                        raise ValueError("unauthorized sprite collision " + name)
                    used.add(grant)
                target[name] = (owner, digest)
    if used != allowed:
        raise ValueError("stale replacement grant")
    return result


def compile_routes(layers, grants, provider, cache=None):
    """Provider renders once per route, then reopens output to verify sprite membership."""
    outputs = {}
    for route, sprites in plan(layers, grants).items():
        key = sha256(json.dumps([route, sprites], sort_keys=True).encode()).hexdigest()
        if cache is not None and key in cache:
            expected, payload = cache[key]
            if sha256(payload).hexdigest() != expected:
                raise ValueError("atlas cache digest mismatch")
        else:
            payload = provider.render(route, dict(sprites))
        actual = list(provider.names(route, payload))
        if sorted(actual) != sorted(sprites):
            raise ValueError("wrong or duplicate packed sprites")
        outputs[route] = (key, payload)
    return outputs
