"""Experimental single-stream CRI adapter. No source waveform is reused."""
import hashlib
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
    return audio


def pack(codec, cue, sheet, data):
    # Provider supplies a local one-stream layout, with a zeroed AWB payload.
    # Keep all archive offsets fixed. Refuse streams larger than the slot.
    buf, old, start, size, tables = codec.audio_layout()
    end = start + size
    if any(buf[start+32:end]) or buf[start:start+4] != b"AFS2":
        raise ValueError("expected blank single-stream template")
    audio = encode(data)
    count = int.from_bytes(audio[12:16], "big")
    if not count or len(audio) > size-32:
        raise ValueError("audio exceeds slot or is empty")
    buf[start+32:start+32+len(audio)] = audio
    # The single entry ends at the ADX boundary. Padding belongs to the archive.
    header = buf[start:start+28]
    header[22:26] = (32+len(audio)).to_bytes(4, "little")
    buf[start:start+28] = header
    pos = tables["header"]
    buf[pos:pos+28] = header
    pos = tables["hash"]
    buf[pos:pos+16] = hashlib.md5(buf[start:end], usedforsecurity=False).digest()
    row = tables["wave"]
    if buf[row:row+5] != bytes.fromhex("ffff020102"):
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
