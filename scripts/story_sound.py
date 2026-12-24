"""Experimental single-stream CRI adapter. No source waveform is reused."""
import hashlib
import struct
import subprocess
from pathlib import Path
import tempfile


def encode(data):
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)/"stream.adx"
        subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-protocol_whitelist",
                        "pipe", "-i", "pipe:0", "-ac", "2", "-ar", "44100",
                        "-c:a", "adpcm_adx", "-f", "adx", str(out)],
                       input=data, check=True, timeout=30)
        audio = out.read_bytes()
    if audio[:2] != b"\x80\0" or audio[7] != 2:
        raise ValueError("invalid stereo ADX")
    # Version 4, no loop, zero initial histories, aligned payload.
    if audio[:8] != bytes.fromhex("8000002003120402") or audio[18:20] != b"\x03\0":
        raise ValueError("unsupported encoder header")
    head = bytearray(2048)
    head[:18] = audio[:18]
    head[2:4] = (len(head) - 4).to_bytes(2, "big")
    head[18] = 4
    head[-6:] = b"(c)CRI"
    return bytes(head) + audio[36:]


def compact(buf, start, size, used):
    """Trim the supported two-entry CPK, retaining sector-aligned ETOC."""
    sector = 2048
    old_end = (start + size + sector - 1) // sector * sector
    new_end = (start + used + sector - 1) // sector * sector
    if (start != 12288 or buf[:4] != b"CPK " or buf[2048:2052] != b"TOC "
            or buf[old_end:old_end+4] != b"ETOC" or not 32 < used <= size):
        raise ValueError("unsupported CPK layout")

    def field(pos, width, expected, value):
        if int.from_bytes(buf[pos:pos+width], "big") != expected:
            raise ValueError(f"unsupported CPK field at {pos}")
        buf[pos:pos+width] = value.to_bytes(width, "big")

    # This provider layout counts both packed and extracted bytes in totals.
    for pos in (2167, 2171):
        field(pos, 4, size, used)
    for pos in (324, 332):
        field(pos, 8, 2 * (6464 + size), 2 * (6464 + used))
    field(284, 8, old_end - 4096, new_end - 4096)
    field(308, 8, old_end, new_end)
    del buf[new_end:old_end]


def pack(codec, cue, sheet, data):
    # Provider supplies a local one-stream layout, with a zeroed AWB payload.
    # Only the end table may move. Refuse streams larger than the slot.
    buf, old, start, size, tables = codec.audio_layout()
    end = start + size
    if any(buf[start+32:end]) or buf[start:start+4] != b"AFS2":
        raise ValueError("expected blank single-stream template")
    audio = encode(data)
    count = int.from_bytes(audio[12:16], "big")
    if not count or len(audio) > size-32:
        raise ValueError("audio exceeds slot or is empty")
    buf[start+32:start+32+len(audio)] = audio
    if buf[start+4:start+22] != bytes.fromhex("01040200010000002000000000001a000000"):
        raise ValueError("expected one aligned stream with id zero")
    end = start + 32 + len(audio)
    compact(buf, start, size, end - start)
    header = buf[start:start+28]
    header[22:26] = (32+len(audio)).to_bytes(4, "little")
    buf[start:start+28] = header
    pos = tables["header"]
    buf[pos:pos+28] = header
    pos = tables["hash"]
    buf[pos:pos+16] = hashlib.md5(buf[start:end], usedforsecurity=False).digest()
    # The native sheet was mixed for a different codec. Its unity gain
    # saturated client output for both short and sector-sized ADX headers.
    # Limit mixer input before playback, independently of device volume.
    volume = tables.get("volume", 4631)
    if not (4096 <= volume <= start - 4 and
            buf[volume:volume+4] == struct.pack(">f", 1.0)):
        raise ValueError("unsupported ACB volume field")
    struct.pack_into(">f", buf, volume, 1 / 128)
    row = tables["wave"]
    if (buf[row:row+5] != bytes.fromhex("ffff020102")
            or buf[row+6:row+8] != bytes.fromhex("ac44")):
        raise ValueError("unsupported waveform table")
    buf[row+2] = 0  # ADX
    buf[row+5] = 1  # no loop
    buf[row+8:row+12] = count.to_bytes(4, "big")
    buf[row+12:row+14] = b"\xff\xff"
    row = tables["cue"]
    buf[row+21:row+25] = (count*1000//44100).to_bytes(4, "big")
    new = sheet.encode("ascii")
    if len(cue) != len(old) or len(new) > len(old):
        raise ValueError("incompatible cue length")
    pos = tables["name"]
    if buf[pos:pos+len(old)] != old:
        raise ValueError("unexpected cue name")
    buf[pos:pos+len(old)] = cue.encode("ascii")
    for suffix in (b".acb", b".awb"):
        buf[:start] = buf[:start].replace(old+suffix, (new+suffix).ljust(len(old)+4, b"\0"))
    buf[:start] = buf[:start].replace(old, new.ljust(len(old), b"\0"))
    return bytes(buf)
