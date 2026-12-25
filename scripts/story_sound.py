"""Single-stream BYO HCA/ADX adapter. No source waveform is reused."""
import hashlib
import json
import os
import re
import struct
import subprocess
from pathlib import Path
import tempfile
import wave


class HcaKey:
    """Local-only key material; its repr never exposes the value."""

    __slots__ = ("_master", "subkey")

    def __init__(self, master, subkey=0):
        if not (0 < master < 2**64 and 0 <= subkey < 2**16):
            raise ValueError("invalid BYO HCA key input")
        self._master = master
        self.subkey = subkey

    def __repr__(self):
        return "HcaKey(<redacted>)"

    def effective_hex(self):
        if self.subkey:
            factor = (self.subkey << 16) | ((~self.subkey + 2) & 0xffff)
            value = (self._master * factor) & (2**64 - 1)
        else:
            value = self._master
        if value == 0:
            raise ValueError("invalid BYO HCA effective key")
        return f"{value:016X}"


def _parse_hex(value, digits):
    if not isinstance(value, str) or not re.fullmatch(
            r"(?:0[xX])?[0-9a-fA-F]{" + str(digits) + r"}", value):
        raise ValueError("invalid BYO HCA key input")
    return int(value.removeprefix("0x").removeprefix("0X"), 16)


def load_hca_key(key_file=None, environ=None):
    """Load one external source, without ever printing or serializing its value."""
    environ = os.environ if environ is None else environ
    env_key = environ.get("LSG_BYO_HCA_KEY")
    env_subkey = environ.get("LSG_BYO_HCA_SUBKEY")
    if key_file is not None and (env_key is not None or env_subkey is not None):
        raise ValueError("choose either HCA key file or environment")
    if key_file is None:
        if env_key is None:
            if env_subkey is not None:
                raise ValueError("HCA subkey requires a key")
            return None
        return HcaKey(_parse_hex(env_key, 16), _parse_hex(env_subkey, 4) if env_subkey else 0)
    path = Path(key_file).resolve()
    if path.is_relative_to(Path(__file__).resolve().parent.parent):
        raise ValueError("BYO HCA key file must be outside the repository")
    raw = path.read_bytes()
    if len(raw) > 256:
        raise ValueError("invalid BYO HCA key file")
    try:
        obj = json.loads(raw)
        if not isinstance(obj, dict) or set(obj) - {"key", "subkey"} or "key" not in obj:
            raise ValueError("invalid BYO HCA key file")
        return HcaKey(_parse_hex(obj["key"], 16),
                      _parse_hex(obj["subkey"], 4) if "subkey" in obj else 0)
    except (UnicodeError, ValueError, TypeError):
        raise ValueError("invalid BYO HCA key file") from None


def crc16(data):
    value = 0
    for byte in data:
        value ^= byte << 8
        for _ in range(8):
            value = ((value << 1) ^ (0x8005 if value & 0x8000 else 0)) & 0xffff
    return value


def sample_count(audio):
    """Accept only our non-looping, stereo HCA profile with valid checksums."""
    if (len(audio) < 96 or audio[:16] != bytes.fromhex("4843410002000060666d74000200ac44")
            or audio[24:28] != b"comp" or audio[40:44] != b"ciph"
            or audio[44:46] not in (b"\0\0", b"\0\x38")
            or audio[46:50] != b"pad\0"):
        raise ValueError("unsupported HCA format or cipher")
    frames, delay, padding = struct.unpack_from(">IHH", audio, 16)
    block = int.from_bytes(audio[28:30], "big")
    n = frames * 1024 - delay - padding
    if (delay != 128 or padding >= 1024 or n <= 0 or block < 8
            or len(audio) != 96 + frames * block
            or crc16(audio[:96]) != 0
            or any(audio[i:i+2] != b"\xff\xff" or crc16(audio[i:i+block]) != 0
                   for i in range(96, len(audio), block))):
        raise ValueError("invalid HCA frame boundaries")
    return n


def encode(data, *, hca_key=None):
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
        cmd = ["dotnet", str(encoder), str(wav), str(out)]
        if hca_key is not None:
            cmd.append("--encrypt-from-stdin")
        child_env = os.environ.copy()
        child_env.pop("LSG_BYO_HCA_KEY", None)
        child_env.pop("LSG_BYO_HCA_SUBKEY", None)
        process = subprocess.run(cmd, input=hca_key.effective_hex().encode() if hca_key else b"",
                                 capture_output=True, env=child_env, timeout=120)
        if process.returncode or process.stdout or process.stderr:
            raise ValueError("HCA encoder failed")
        audio = out.read_bytes()
        if audio[44:46] != (b"\0\x38" if hca_key else b"\0\0"):
            raise ValueError("unexpected HCA cipher")
        with wave.open(str(wav)) as pcm:
            if sample_count(audio) != pcm.getnframes():
                raise ValueError("HCA duration mismatch")
        return audio


def adx_sample_count(audio):
    """Read standard, unmodified FFmpeg ADX v3 metadata."""
    if (len(audio) < 36 or audio[:8] != b"\x80\0\0\x20\x03\x12\x04\x02"
            or int.from_bytes(audio[8:12], "big") != 44100
            or audio[18] != 3 or audio[30:36] != b"(c)CRI"):
        raise ValueError("unsupported ADX v3 header")
    samples = int.from_bytes(audio[12:16], "big")
    if samples <= 0:
        raise ValueError("invalid ADX sample count")
    return samples


def encode_adx(data):
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "output.adx"
        process = subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-xerror",
                                  "-protocol_whitelist", "pipe", "-i", "pipe:0", "-map", "0:a:0",
                                  "-ac", "2", "-ar", "44100", "-c:a", "adpcm_adx", str(out)],
                                 input=data, capture_output=True, timeout=30)
        if process.returncode:
            raise ValueError("ADX encoder failed")
        audio = out.read_bytes()
        adx_sample_count(audio)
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


def blob(buf, table_pos, name):
    table = fields(buf, table_pos)
    offset, kind = table.get(name, (None, None))
    if kind != 0x5b:
        raise ValueError("missing ACB blob " + name)
    delta, length = struct.unpack_from(">II", buf, offset)
    data = table_pos + 8 + struct.unpack_from(">I", buf, table_pos + 16)[0]
    position = data + delta
    if length <= 0 or position < 4096 or position + length > 4096 + 6464:
        raise ValueError("invalid ACB blob " + name)
    return position, length


def embedded_awb_fields(buf):
    header_table, header_size = blob(buf, 4096, "StreamAwbAfs2Header")
    hash_table, hash_size = blob(buf, 4096, "StreamAwbHash")
    if header_size < 32 or hash_size < 32:
        raise ValueError("invalid embedded AWB tables")
    header_pos, header_length = blob(buf, header_table, "Header")
    hash_pos, hash_length = blob(buf, hash_table, "Hash")
    if header_length != 28 or hash_length != 16:
        raise ValueError("invalid embedded AWB metadata")
    return header_pos, hash_pos


def update_acb(buf, samples, *, encode_type=2, acb_volume=1.0):
    root = fields(buf, 4096)

    def column(table, name, kind):
        pos, actual = table.get(name, (None, None))
        if actual != kind:
            raise ValueError(f"unexpected UTF field {name}")
        return pos

    def child(name):
        pos, size = blob(buf, 4096, name)
        if size < 32 or pos + size > 4096 + 6464 or struct.unpack_from(">I", buf, pos+4)[0]+8 > size:
            raise ValueError(f"invalid ACB child {name}")
        return fields(buf, pos)

    volume = column(root, "AcbVolume", 0x58)
    if struct.unpack_from(">f", buf, volume)[0] != 1.0:
        raise ValueError("expected unity AcbVolume")
    if not (0 < acb_volume <= 1.0):
        raise ValueError("invalid AcbVolume")
    struct.pack_into(">f", buf, volume, acb_volume)
    wave = child("WaveformTable")
    for name, expected in (("EncodeType", 2), ("Streaming", 1), ("NumChannels", 2)):
        if buf[column(wave, name, 0x50)] != expected:
            raise ValueError(f"unexpected {name}")
    if encode_type not in (0, 2):
        raise ValueError("unsupported audio codec")
    buf[column(wave, "EncodeType", 0x50)] = encode_type
    for name, expected in (("SamplingRate", 44100), ("StreamAwbId", 0),
                           ("StreamAwbPortNo", 0), ("MemoryAwbId", 65535)):
        if struct.unpack_from(">H", buf, column(wave, name, 0x52))[0] != expected:
            raise ValueError(f"unexpected {name}")
    buf[column(wave, "LoopFlag", 0x50)] = 1
    struct.pack_into(">H", buf, column(wave, "ExtensionData", 0x52), 65535)
    struct.pack_into(">I", buf, column(wave, "NumSamples", 0x54), samples)
    struct.pack_into(">I", buf, column(child("CueTable"), "Length", 0x54),
                     samples * 1000 // 44100)


def normalize_byo_bgm_sequence(buf):
    """Remove the two attenuating commands from the known native BGM template."""
    original = bytes.fromhex("00410400000000005702003c006f0400002710")
    final = bytes.fromhex("006f0400002710")
    table_pos, _ = blob(buf, 4096, "SeqCommandTable")
    row, kind = fields(buf, table_pos).get("Command", (None, None))
    command_pos, length = blob(buf, table_pos, "Command")
    if (kind != 0x5b or length != len(original)
            or buf[command_pos:command_pos+length] != original):
        raise ValueError("unexpected native BGM Sequence command")
    struct.pack_into(">I", buf, row + 4, len(final))
    buf[command_pos:command_pos+len(final)] = final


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


def pack(codec, cue, sheet, data, *, hca_key=None, audio_codec="hca", acb_volume=1.0):
    # Provider supplies a local one-stream layout, with a zeroed AWB payload.
    # Only the end table may move. Refuse streams larger than the slot.
    buf, old, start, size, tables = codec.audio_layout()
    end = start + size
    if any(buf[start+32:end]) or buf[start:start+4] != b"AFS2":
        raise ValueError("expected blank single-stream template")
    if audio_codec == "hca":
        audio = encode(data, hca_key=hca_key)
        count = sample_count(audio)
        encode_type = 2
        subkey = hca_key.subkey if hca_key else 0
    elif audio_codec == "adx" and hca_key is None:
        audio = encode_adx(data)
        count = adx_sample_count(audio)
        encode_type = 0
        subkey = 0
    else:
        raise ValueError("unsupported audio codec or key combination")
    if not count or len(audio) > size-32:
        raise ValueError("audio exceeds slot or is empty")
    header_pos, hash_pos = embedded_awb_fields(buf)
    buf[start+32:start+32+len(audio)] = audio
    if buf[start+4:start+22] != bytes.fromhex("01040200010000002000000000001a000000"):
        raise ValueError("expected one aligned stream with id zero")
    buf[start+14:start+16] = subkey.to_bytes(2, "little")
    end = start + 32 + len(audio)
    compact(buf, start, size, end - start)
    header = buf[start:start+28]
    header[22:26] = (32+len(audio)).to_bytes(4, "little")
    buf[start:start+28] = header
    buf[header_pos:header_pos+28] = header
    buf[hash_pos:hash_pos+16] = hashlib.md5(buf[start:end], usedforsecurity=False).digest()
    update_acb(buf, count, encode_type=encode_type, acb_volume=acb_volume)
    if hca_key is not None and cue.startswith("BGM_EVENT_") and sheet == cue:
        normalize_byo_bgm_sequence(buf)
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
    if (buf[header_pos:header_pos+28] != buf[start:start+28]
            or buf[hash_pos:hash_pos+16] != hashlib.md5(buf[start:end], usedforsecurity=False).digest()
            or buf[start+32:start+32+len(audio)] != audio):
        raise ValueError("invalid packed AWB metadata")
    return bytes(buf)
