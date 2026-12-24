"""Single-stream HCA adapter. No source waveform is reused."""
import hashlib
import struct
import subprocess
from pathlib import Path
import tempfile
import wave


def sample_count(audio):
    """Accept only our non-looping, unencrypted stereo HCA profile."""
    if (len(audio) < 96 or audio[:16] != bytes.fromhex("4843410002000060666d74000200ac44")
            or audio[24:28] != b"comp" or audio[40:50] != b"ciph\0\0pad\0"):
        raise ValueError("unsupported HCA format or cipher")
    frames, delay, padding = struct.unpack_from(">IHH", audio, 16)
    block = int.from_bytes(audio[28:30], "big")
    n = frames * 1024 - delay - padding
    if (delay != 128 or padding >= 1024 or n <= 0 or block < 8
            or len(audio) != 96 + frames * block
            or any(audio[i:i+2] != b"\xff\xff" for i in range(96, len(audio), block))):
        raise ValueError("invalid HCA frame boundaries")
    return n


def encode(data):
    encoder = Path(__file__).with_name("hca") / "bin/Release/net10.0/Encoder.dll"
    if not encoder.is_file():
        raise ValueError("build the HCA encoder with dotnet build scripts/hca -c Release")
    with tempfile.TemporaryDirectory() as tmp:
        wav = Path(tmp) / "input.wav"
        out = Path(tmp) / "output.hca"
        subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-xerror",
                        "-protocol_whitelist", "pipe", "-i", "pipe:0", "-map", "0:a:0",
                        "-ac", "2", "-ar", "44100", "-c:a", "pcm_s16le", str(wav)],
                       input=data, check=True, timeout=30)
        subprocess.run(["dotnet", str(encoder), str(wav), str(out)], check=True, timeout=120)
        audio = out.read_bytes()
        with wave.open(str(wav)) as pcm:
            if sample_count(audio) != pcm.getnframes():
                raise ValueError("HCA duration mismatch")
        return audio


def fields(buf, pos):
    """Resolve per-row UTF columns in a single-row ACB table."""
    size, _, rows, strings, data, _, columns, width, count = struct.unpack_from(
        ">IHHIIIHHI", buf, pos+4)
    base = pos + 8
    if (buf[pos:pos+4] != b"@UTF" or count != 1
            or not 24 + columns*5 <= rows <= rows+width <= strings <= data <= size
            or base + size > 4096 + 6464):
        raise ValueError("unsupported UTF table")
    result = {}
    offset = base + rows
    for i in range(columns):
        kind, key = struct.unpack_from(">BI", buf, pos+32+i*5)
        start = base + strings + key
        end = buf.find(b"\0", start, base+data)
        if not 0x50 <= kind <= 0x5b or end < start:
            raise ValueError("unsupported UTF column")
        name = buf[start:end].decode("ascii")
        if name in result:
            raise ValueError("duplicate UTF column")
        result[name] = (offset, kind)
        offset += (1, 1, 2, 2, 4, 4, 8, 8, 4, 8, 4, 8)[kind & 15]
    if offset != base + rows + width:
        raise ValueError("invalid UTF row width")
    return result


def update_acb(buf, samples):
    root = fields(buf, 4096)

    def column(table, name, kind):
        pos, actual = table.get(name, (None, None))
        if actual != kind:
            raise ValueError(f"unexpected UTF field {name}")
        return pos

    def child(name):
        delta, size = struct.unpack_from(">II", buf, column(root, name, 0x5b))
        pos = 4104 + struct.unpack_from(">I", buf, 4112)[0] + delta
        if size < 32 or pos + size > 4096 + 6464 or struct.unpack_from(">I", buf, pos+4)[0]+8 > size:
            raise ValueError(f"invalid ACB child {name}")
        return fields(buf, pos)

    volume = column(root, "AcbVolume", 0x58)
    if struct.unpack_from(">f", buf, volume)[0] != 1.0:
        raise ValueError("expected unity AcbVolume")
    wave = child("WaveformTable")
    for name, expected in (("EncodeType", 2), ("Streaming", 1), ("NumChannels", 2)):
        if buf[column(wave, name, 0x50)] != expected:
            raise ValueError(f"unexpected {name}")
    for name, expected in (("SamplingRate", 44100), ("StreamAwbId", 0),
                           ("StreamAwbPortNo", 0), ("MemoryAwbId", 65535)):
        if struct.unpack_from(">H", buf, column(wave, name, 0x52))[0] != expected:
            raise ValueError(f"unexpected {name}")
    buf[column(wave, "LoopFlag", 0x50)] = 1
    struct.pack_into(">H", buf, column(wave, "ExtensionData", 0x52), 65535)
    struct.pack_into(">I", buf, column(wave, "NumSamples", 0x54), samples)
    struct.pack_into(">I", buf, column(child("CueTable"), "Length", 0x54),
                     samples * 1000 // 44100)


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
    count = sample_count(audio)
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
    update_acb(buf, count)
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
