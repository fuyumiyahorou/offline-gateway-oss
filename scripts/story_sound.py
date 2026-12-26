"""Single-stream BYO HCA/ADX adapter. No source waveform is reused."""
import hashlib
import json
import math
import os
import re
import struct
import subprocess
from array import array
from io import BytesIO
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


def hca_details(audio):
    """Validate our mono/stereo HCA profile and return (samples, loop points)."""
    if (len(audio) < 96 or audio[:6] != bytes.fromhex("484341000200")
            or audio[8:12] != b"fmt\0"
            or audio[12:14] not in (b"\1\0", b"\2\0")
            or audio[14:16] != b"\xac\x44"
            or audio[24:28] != b"comp"):
        raise ValueError("unsupported HCA format or cipher")
    header = int.from_bytes(audio[6:8], "big")
    looping = audio[40:44] == b"loop"
    cipher_at = 56 if looping else 40
    if (header < 96 or header > 4096 or header > len(audio)
            or audio[cipher_at:cipher_at+4] != b"ciph"
            or audio[cipher_at+4:cipher_at+6] not in (b"\0\0", b"\0\x38")
            or audio[cipher_at+6:cipher_at+10] != b"pad\0"):
        raise ValueError("unsupported HCA format or cipher")
    frames, delay, padding = struct.unpack_from(">IHH", audio, 16)
    block = int.from_bytes(audio[28:30], "big")
    n = frames * 1024 - delay - padding
    if (delay < 128 or padding >= 1024 or n <= 0 or block < 8
            or len(audio) != header + frames * block
            or crc16(audio[:header]) != 0
            or any(audio[i:i+2] != b"\xff\xff" or crc16(audio[i:i+block]) != 0
                   for i in range(header, len(audio), block))):
        raise ValueError("invalid HCA frame boundaries")
    loop = None
    if looping:
        first, last, before, after = struct.unpack_from(">IIHH", audio, 44)
        start = first * 1024 + before - delay
        end = (last + 1) * 1024 - after - delay
        if not 0 <= start < end <= n:
            raise ValueError("invalid HCA loop points")
        loop = (start, end)
    return n, loop


def sample_count(audio):
    return hca_details(audio)[0]


def add_wave_loop(path, start, end):
    """Append a standard RIFF smpl chunk for the HCA encoder."""
    with path.open("r+b") as handle:
        handle.seek(0, 2)
        handle.write(b"smpl" + struct.pack("<I", 60))
        handle.write(struct.pack("<9I", 0, 0, 0, 60, 0, 0, 0, 1, 0))
        handle.write(struct.pack("<6I", 0, 0, start, end, 0, 0))
        size = handle.tell()
        handle.seek(4)
        handle.write(struct.pack("<I", size - 8))


def unclipped_pcm(path):
    with wave.open(str(path), "rb") as pcm:
        while True:
            data = pcm.readframes(65536)
            if not data:
                return
            samples = array("h")
            samples.frombytes(data)
            if any(value in (-32768, 32767) for value in samples):
                raise ValueError("input PCM clipped after gain adjustment")


def input_level(linear, gain_db=0.0):
    """Combine a per-cue linear multiplier with optional global attenuation."""
    if not isinstance(gain_db, (int, float)) or not math.isfinite(gain_db) or not -96 <= gain_db <= 0:
        raise ValueError("gain in dB must be finite and between -96 and 0")
    if not isinstance(linear, (int, float)) or not math.isfinite(linear) or not 0 < linear <= 1:
        raise ValueError("invalid input gain")
    return linear * 10 ** (gain_db / 20)


def encode(data, *, hca_key=None, input_gain=1.0, loop_start=None, loop_end=None,
           channels=2):
    input_gain = input_level(input_gain)
    if channels not in (1, 2):
        raise ValueError("unsupported channel count")
    if (loop_start is None) != (loop_end is None):
        raise ValueError("loop points must be supplied together")
    if loop_start is not None and (not isinstance(loop_start, int) or isinstance(loop_start, bool)
                                   or not isinstance(loop_end, int) or isinstance(loop_end, bool)
                                   or not 0 <= loop_start < loop_end < 2**32):
        raise ValueError("invalid loop points")
    encoder = Path(__file__).with_name("hca") / "bin/Release/net10.0/Encoder.dll"
    if not encoder.is_file():
        raise ValueError("build the HCA encoder with dotnet build scripts/hca -c Release")
    with tempfile.TemporaryDirectory() as tmp:
        wav = Path(tmp) / "input.wav"
        out = Path(tmp) / "output.hca"
        cmd = ["ffmpeg", "-nostdin", "-v", "error", "-xerror",
               "-protocol_whitelist", "pipe", "-i", "pipe:0", "-map", "0:a:0"]
        if input_gain != 1.0:
            cmd += ["-af", f"volume={input_gain:.8f}"]
        cmd += ["-ac", str(channels), "-ar", "44100", "-c:a", "pcm_s16le", str(wav)]
        subprocess.run(cmd,
                       input=data, check=True, timeout=30)
        with wave.open(str(wav)) as pcm:
            source_samples = pcm.getnframes()
        if input_gain != 1.0 or channels == 1:
            unclipped_pcm(wav)
        if loop_start is not None:
            if loop_end > source_samples:
                raise ValueError("loop end exceeds source samples")
            add_wave_loop(wav, loop_start, loop_end)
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
        if audio[12:14] != bytes((channels, 0)):
            raise ValueError("unexpected HCA channel count")
        cipher_at = 56 if loop_start is not None else 40
        if audio[cipher_at+4:cipher_at+6] != (b"\0\x38" if hca_key else b"\0\0"):
            raise ValueError("unexpected HCA cipher")
        count, loop = hca_details(audio)
        if (loop != ((loop_start, loop_end) if loop_start is not None else None)
                or (loop is None and count != source_samples)
                or (loop is not None and not loop_end <= count < loop_end + 1024)):
            raise ValueError("HCA duration or loop mismatch")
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


def expand(buf, start, size, needed):
    """Grow only the known blank AWB slot, retaining the two-entry CPK layout."""
    if needed <= size:
        return size
    if needed > 64 * 1024 * 1024:
        raise ValueError("audio exceeds supported CPK capacity")
    sector = 2048
    old_end = (start + size + sector - 1) // sector * sector
    new_size = (needed + sector - 1) // sector * sector
    new_end = (start + new_size + sector - 1) // sector * sector
    if (start != 12288 or buf[:4] != b"CPK " or buf[2048:2052] != b"TOC "
            or buf[old_end:old_end+4] != b"ETOC" or any(buf[start+32:old_end])):
        raise ValueError("unsupported blank CPK slot expansion")

    def field(pos, width, expected, value):
        if int.from_bytes(buf[pos:pos+width], "big") != expected:
            raise ValueError("unsupported CPK expansion field")
        buf[pos:pos+width] = value.to_bytes(width, "big")

    buf[old_end:old_end] = bytes(new_end - old_end)
    for pos in (2167, 2171):
        field(pos, 4, size, new_size)
    for pos in (324, 332):
        field(pos, 8, 2 * (6464 + size), 2 * (6464 + new_size))
    field(284, 8, old_end - 4096, new_end - 4096)
    field(308, 8, old_end, new_end)
    return new_size


def pack(codec, cue, sheet, data, *, hca_key=None, audio_codec="hca", acb_volume=1.0,
         input_gain=1.0, loop_start=None, loop_end=None):
    # Provider supplies a local one-stream layout, with a zeroed AWB payload.
    # Only the end table may move. Refuse streams larger than the slot.
    buf, old, start, size, tables = codec.audio_layout()
    end = start + size
    if any(buf[start+32:end]) or buf[start:start+4] != b"AFS2":
        raise ValueError("expected blank single-stream template")
    if audio_codec == "hca":
        audio = encode(data, hca_key=hca_key, input_gain=input_gain,
                       loop_start=loop_start, loop_end=loop_end)
        count, loop = hca_details(audio)
        if loop != ((loop_start, loop_end) if loop_start is not None else None):
            raise ValueError("packed HCA loop mismatch")
        encode_type = 2
        subkey = hca_key.subkey if hca_key else 0
    elif audio_codec == "adx" and hca_key is None and input_gain == 1.0 and loop_start is None and loop_end is None:
        audio = encode_adx(data)
        count = adx_sample_count(audio)
        encode_type = 0
        subkey = 0
    else:
        raise ValueError("unsupported audio codec or key combination")
    if not count:
        raise ValueError("empty audio")
    size = expand(buf, start, size, 32 + len(audio))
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


_UTF_WIDTH = {0: 1, 1: 1, 2: 2, 3: 2, 4: 4, 5: 4,
              6: 8, 7: 8, 8: 4, 10: 4, 11: 8}


class VoiceUtf:
    """Bounded reader for the BYO provider's multi-row ACB template."""

    def __init__(self, data, start, limit=None):
        if data[start:start+4] != b"@UTF":
            raise ValueError("missing voice UTF table")
        self.data, self.start = data, start
        self.length = int.from_bytes(data[start+4:start+8], "big") + 8
        if limit is not None and self.length > limit:
            raise ValueError("nested voice UTF exceeds blob")
        at = lambda offset, width: int.from_bytes(data[start+offset:start+offset+width], "big")
        self.rows = start + 8 + at(10, 2)
        self.strings = start + 8 + at(12, 4)
        self.blobs = start + 8 + at(16, 4)
        columns, self.width, self.count = at(24, 2), at(26, 2), at(28, 4)
        if not (start+32+columns*5 <= self.rows <= self.strings
                <= self.blobs <= start+self.length):
            raise ValueError("invalid voice UTF offsets")
        self.fields = {}
        self.constants = {}
        pos, offset = start+32, 0
        for _ in range(columns):
            flag = data[pos]
            kind, storage = flag & 15, flag & 0xf0
            if kind not in _UTF_WIDTH:
                raise ValueError("unsupported voice UTF field")
            name = self.string(at(pos-start+1, 4))
            pos += 5
            if storage == 0x30:
                self.constants[name] = (pos, kind)
                pos += _UTF_WIDTH[kind]
            elif storage == 0x50:
                self.fields[name] = (offset, kind)
                offset += _UTF_WIDTH[kind]
            elif storage not in (0, 0x10):
                raise ValueError("unsupported voice UTF storage")
        if pos > self.rows or offset > self.width or self.rows+self.width*self.count > self.strings:
            raise ValueError("voice UTF rows overlap")

    def string(self, delta):
        start = self.strings + delta
        end = self.data.find(b"\0", start, self.blobs)
        if end < start:
            raise ValueError("invalid voice UTF string")
        return bytes(self.data[start:end]).decode("utf-8")

    def position(self, name, row, kind):
        if not 0 <= row < self.count or self.fields.get(name, (None, None))[1] != kind:
            raise ValueError("missing voice UTF field " + name)
        return self.rows + row*self.width + self.fields[name][0]

    def value(self, name, row, kind):
        if name in self.constants:
            pos, actual = self.constants[name]
            if actual != kind:
                raise ValueError("voice UTF constant type")
        else:
            pos = self.position(name, row, kind)
        return int.from_bytes(self.data[pos:pos+_UTF_WIDTH[kind]], "big")

    def put(self, name, row, kind, value):
        pos = self.position(name, row, kind)
        self.data[pos:pos+_UTF_WIDTH[kind]] = value.to_bytes(_UTF_WIDTH[kind], "big")

    def put_constant(self, name, kind, value):
        pos, actual = self.constants[name]
        if actual != kind:
            raise ValueError("voice UTF constant type")
        self.data[pos:pos+_UTF_WIDTH[kind]] = value.to_bytes(_UTF_WIDTH[kind], "big")

    def blob(self, name, row=0):
        pos = self.position(name, row, 11)
        delta, length = struct.unpack_from(">II", self.data, pos)
        address = self.blobs + delta
        if length <= 0 or address+length > self.start+self.length:
            raise ValueError("invalid voice UTF blob")
        return address, length

    def child(self, name):
        pos, size = self.blob(name)
        return VoiceUtf(self.data, pos, size)


def _align(value, width):
    return (value+width-1)//width*width


def _voice_awb(streams, subkey):
    count = len(streams)
    if not 1 <= count <= 65535:
        raise ValueError("voice stream count")
    header_size = 16 + count*2 + (count+1)*4
    bank = bytearray(_align(header_size, 32))
    bank[:8] = b"AFS2\x01\x04\x02\x00"
    struct.pack_into("<IHH", bank, 8, count, 32, subkey)
    offset_base = 16 + count*2
    for i, stream in enumerate(streams):
        if not stream or len(bank)+len(stream) > 64*1024*1024:
            raise ValueError("voice bank capacity")
        struct.pack_into("<H", bank, 16+i*2, i)
        bank.extend(bytes(_align(len(bank), 32)-len(bank)))
        struct.pack_into("<I", bank, offset_base+i*4, len(bank))
        bank.extend(stream)
    struct.pack_into("<I", bank, offset_base+count*4, len(bank))
    return bytes(bank), bytes(bank[:header_size+2])


def pack_voices(codec, sheet, voices, *, hca_key, acb_volume=1.0,
                template_count=None):
    """Fill a local multi-cue mono template with generated, encrypted streams.

    The BYO provider supplies voice_layout(count): (CPK bytes, old sheet name,
    ACB offset, ACB size, AWB offset, AWB size). Its ACB must have exactly
    count cue, cue-name and waveform rows. All AWB streams are replaced.
    """
    voices = list(voices)
    if hca_key is None or not 0 < acb_volume <= 1:
        raise ValueError("voice HCA key and volume required")
    if not voices or len({row[0] for row in voices}) != len(voices):
        raise ValueError("duplicate or empty voice cue list")
    if not sheet.isascii() or not sheet.replace("_", "").isalnum():
        raise ValueError("invalid voice sheet")
    count = len(voices) if template_count is None else template_count
    if not isinstance(count, int) or not len(voices) <= count <= 65535:
        raise ValueError("voice template capacity")
    if count > len(voices):
        prefix = voices[0][0][:3]
        if prefix not in ("0_B", "0_V") or any(
                cue != f"{prefix}{i:03d}" for i, (cue, _, _) in enumerate(voices)):
            raise ValueError("padded voice bank requires dense cues from zero")
    template, old, acb_start, acb_size, awb_start, awb_size = codec.voice_layout(count)
    if not isinstance(old, bytes) or len(old) != len(sheet) or old == sheet.encode():
        raise ValueError("incompatible voice sheet template")
    original = bytes(template)
    old_end = _align(awb_start+awb_size, 2048)
    if (original[:4] != b"CPK " or original[2048:2052] != b"TOC "
            or original[old_end:old_end+4] != b"ETOC"
            or acb_start != 4096 or acb_start+acb_size > awb_start
            or awb_start % 2048 or len(original) < old_end+4):
        raise ValueError("unsupported voice CPK layout")
    streams = [encode(data, hca_key=hca_key, input_gain=gain, channels=1)
               for _, data, gain in voices]
    if count > len(voices):
        filler = BytesIO()
        with wave.open(filler, "wb") as writer:
            writer.setparams((1, 2, 44100, 0, "NONE", ""))
            writer.writeframes(bytes(4410 * 2))
        silence = encode(filler.getvalue(), hca_key=hca_key, channels=1)
        for i in range(len(voices), count):
            voices.append((f"{prefix}{i:03d}", None, 1.0))
            streams.append(silence)
    bank, header = _voice_awb(streams, hca_key.subkey)
    acb = bytearray(original[acb_start:acb_start+acb_size])
    root = VoiceUtf(acb, 0)
    cues, names, waves = (root.child(name) for name in
                          ("CueTable", "CueNameTable", "WaveformTable"))
    sequences, tracks, events, synths = (root.child(name) for name in
                                         ("SequenceTable", "TrackTable",
                                          "TrackEventTable", "SynthTable"))
    if (cues.count, names.count, waves.count, sequences.count, tracks.count,
            events.count, synths.count) != (count,) * 7:
        raise ValueError("voice template cue count differs")
    if "LoopFlag" in waves.constants:
        waves.put_constant("LoopFlag", 0, 0)
    seen = set()
    for row in range(count):
        index = names.value("CueIndex", row, 2)
        if index >= count or index in seen:
            raise ValueError("invalid voice cue index")
        seen.add(index)
        cue, _, _ = voices[index]
        if not cue.isascii() or not cue.replace("_", "").isalnum():
            raise ValueError("invalid voice cue name")
        offset = names.value("CueName", row, 10)
        start = names.strings + offset
        end = acb.find(b"\0", start, names.blobs)
        if end-start != len(cue):
            raise ValueError("voice cue width differs from template")
        acb[start:end] = cue.encode("ascii")
        if (cues.value("CueId", index, 4) != index
                or cues.value("ReferenceType", index, 0) != 3
                or cues.value("ReferenceIndex", index, 2) != index
                or sequences.value("NumTracks", index, 2) != 1
                or tracks.value("EventIndex", index, 2) != index):
            raise ValueError("voice cue graph identity differs")
        pos, size = sequences.blob("TrackIndex", index)
        if size != 2 or acb[pos:pos+size] != index.to_bytes(2, "big"):
            raise ValueError("voice sequence track differs")
        pos, size = synths.blob("ReferenceItems", index)
        if size != 4 or acb[pos:pos+size] != b"\0\1" + index.to_bytes(2, "big"):
            raise ValueError("voice synth waveform differs")
        pos, size = events.blob("Command", index)
        if size != 10 or acb[pos+5:pos+7] != index.to_bytes(2, "big"):
            raise ValueError("voice track command differs")
        if waves.value("NumChannels", index, 0) != 1 or waves.value("StreamAwbId", index, 2) != index:
            raise ValueError("voice waveform identity differs")
        samples = sample_count(streams[index])
        cues.put("Length", index, 4, samples*1000//44100)
        waves.put("NumSamples", index, 4, samples)
        if "LoopFlag" in waves.fields:
            waves.put("LoopFlag", index, 0, 0)
    hp, hs = root.child("StreamAwbAfs2Header").blob("Header")
    mp, ms = root.child("StreamAwbHash").blob("Hash")
    if hs != len(header) or ms != 16:
        raise ValueError("voice AWB metadata width differs")
    acb[hp:hp+hs] = header
    acb[mp:mp+ms] = hashlib.md5(bank, usedforsecurity=False).digest()
    if old not in acb:
        raise ValueError("voice ACB sheet name missing")
    acb = acb.replace(old, sheet.encode())
    new_end = _align(awb_start+len(bank), 2048)
    result = bytearray(original[:awb_start])
    result[acb_start:acb_start+acb_size] = acb
    result.extend(bank)
    result.extend(bytes(new_end-len(result)))
    result.extend(original[old_end:])
    for pos, width, expected, value in (
        (2167, 4, awb_size, len(bank)), (2171, 4, awb_size, len(bank)),
        (324, 8, 2*(acb_size+awb_size), 2*(acb_size+len(bank))),
        (332, 8, 2*(acb_size+awb_size), 2*(acb_size+len(bank))),
        (284, 8, old_end-4096, new_end-4096), (308, 8, old_end, new_end)):
        if int.from_bytes(result[pos:pos+width], "big") != expected:
            raise ValueError("voice CPK size field differs")
        result[pos:pos+width] = value.to_bytes(width, "big")
    prefix = result[:awb_start].replace(old, sheet.encode())
    if len(prefix) != awb_start or sheet.encode() not in prefix:
        raise ValueError("voice CPK sheet replacement failed")
    result[:awb_start] = prefix
    if (bytes(result[acb_start:acb_start+acb_size]) != bytes(acb)
            or bytes(result[awb_start:awb_start+len(bank)]) != bank):
        raise ValueError("voice CPK readback differs")
    return bytes(result)
