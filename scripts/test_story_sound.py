"""Offline-only HCA calibration gate. Never open an audio device."""
from array import array
from cmath import exp
import hashlib
from io import BytesIO
from math import log10, tau
from pathlib import Path
import runpy
import struct
import subprocess
import sys
import unittest
import wave

import story_sound
from story_probe import probe, analyze, TONES, MULTI


def spectrum(samples, rate):
    """Radix-2 FFT over a contiguous window, padded for sub-Hz bins."""
    n = 65536
    data = list(samples[:n])
    data.extend([0] * (n - len(data)))
    j = 0
    for i in range(1, n):
        bit = n >> 1
        while j & bit:
            j ^= bit
            bit >>= 1
        j ^= bit
        if i < j:
            data[i], data[j] = data[j], data[i]
    size = 2
    while size <= n:
        half = size // 2
        for k in range(half):
            factor = exp(-1j * tau * k / size)
            for i in range(k, n, size):
                a, b = data[i], factor * data[i + half]
                data[i], data[i + half] = a + b, a - b
        size *= 2
    return max(range(n // 2), key=lambda i: abs(data[i])) * rate / n


def check_stream(audio, reference, bands):
    frames = story_sound.sample_count(audio)
    raw = subprocess.run(["ffmpeg", "-v", "error", "-xerror", "-f", "hca",
                          "-i", "pipe:0", "-f", "s16le", "pipe:1"],
                         input=audio, check=True, capture_output=True, timeout=15).stdout
    pcm, source = array("h", raw), array("h", reference)
    if sys.byteorder != "little":
        pcm.byteswap()
        source.byteswap()
    # FFmpeg may expose the full transform frames, including encoder delay.
    if len(pcm) == int.from_bytes(audio[16:20], "big") * 2048:
        pcm = pcm[256:256+frames*2]
    if len(pcm) != frames*2 or len(source) != len(pcm):
        raise ValueError("incorrect duration")
    peak = 20 * log10(max(map(abs, pcm)) / 32768)
    clips = sum(x in (-32768, 32767) for x in pcm)
    # Allow one common polarity inversion, never independent channel flips.
    sign = 1 if sum(x*y for x, y in zip(source, pcm)) > 0 else -1
    noise = sum((x-sign*y)**2 for x, y in zip(source, pcm))
    snr = 10 * log10(sum(x*x for x in source) / max(noise, 1))
    freq = [spectrum(pcm[i::2], 44100) for i in (0, 1)]
    metrics = dict(seconds=frames/44100, peak_dbfs=peak, clips=clips, hz=freq, snr_db=snr)
    if frames == 176400:
        stats = metrics["channels"] = analyze(pcm, 44100, bands)
        if any(x["worst_snr_db"] < 30 or x["max_error_rms"] > .25 for x in stats):
            raise ValueError(metrics)
        if bands == TONES and abs(20*log10(stats[0]["max_amplitude"]/stats[1]["max_amplitude"])) > .3:
            raise ValueError(metrics)
    if not (-15 <= peak <= -9 and clips == 0 and snr >= 35
            and all(min(abs(f-hz) for hz in band) < 1 for f, band in zip(freq, bands))):
        raise ValueError(metrics)
    return metrics


def extract(cpk):
    # Independent read-back of the provider's two-entry CPK and single AFS2 row.
    toc = 2064
    row = toc + 8 + int.from_bytes(cpk[toc+10:toc+12], "big")
    row += int.from_bytes(cpk[toc+26:toc+28], "big")
    size, extracted, offset = struct.unpack_from(">IIQ", cpk, row + 4)
    awb = cpk[2048 + offset:2048 + offset + size]
    if size != extracted or awb[:4] != b"AFS2":
        raise ValueError("bad stream TOC")
    alignment, _, ident, begin, end = struct.unpack_from("<HHHII", awb, 12)
    if (alignment, ident, begin, end) != (32, 0, 26, size) or len(awb) != end:
        raise ValueError("bad stream boundary")
    return awb[(begin + alignment - 1) // alignment * alignment:end]


class Blank:
    @staticmethod
    def audio_layout():
        start, size = 12288, 262144
        buf = bytearray(start + size + 4)
        buf[:4], buf[2048:2052], buf[-4:] = b"CPK ", b"TOC ", b"ETOC"
        struct.pack_into(">H", buf, 2074, 67)
        struct.pack_into(">H", buf, 2090, 24)
        struct.pack_into(">IIQ", buf, 2167, size, size, start - 2048)
        for pos, val in [(284, start+size-4096), (308, start+size),
                         (324, 2*(6464+size)), (332, 2*(6464+size))]:
            struct.pack_into(">Q", buf, pos, val)
        buf[start:start+22] = bytes.fromhex("4146533201040200010000002000000000001a000000")
        def table(pos, columns):
            names = bytearray()
            row = 24 + 5*len(columns)
            values = bytearray()
            for i, (key, kind, value) in enumerate(columns):
                struct.pack_into(">BI", buf, pos+32+i*5, kind, len(names))
                names.extend(key.encode() + b"\0")
                values.extend(struct.pack({80: ">B", 82: ">H", 84: ">I", 88: ">f", 91: ">Q"}[kind], value))
            struct.pack_into(">4sIHHIIIHHI", buf, pos, b"@UTF", 6456 if pos == 4096 else 248,
                             1, row, row+len(values), 248, 0, len(columns), len(values), 1)
            offset = pos+8+row
            buf[offset:offset+len(values+names)] = values+names

        table(4096, [("AcbVolume", 88, 1.), ("WaveformTable", 91, 256),
                     ("CueTable", 91, (256 << 32) + 256)])
        table(4352, [("MemoryAwbId", 82, 65535), ("EncodeType", 80, 2),
                     ("Streaming", 80, 1), ("NumChannels", 80, 2), ("LoopFlag", 80, 2),
                     ("SamplingRate", 82, 44100), ("NumSamples", 84, 0),
                     ("ExtensionData", 82, 0), ("StreamAwbPortNo", 82, 0), ("StreamAwbId", 82, 0)])
        table(4608, [("Length", 84, 0)])
        buf[5500:5513] = b"template_name"
        return buf, b"template_name", start, size, dict(header=5200, hash=5300, name=5500)


class SoundTests(unittest.TestCase):
    def test_layout(self):
        buf = Blank.audio_layout()[0]
        struct.pack_into(">f", buf, 4143, .5)
        with self.assertRaisesRegex(ValueError, "unity"):
            story_sound.update_acb(buf, 1)

    def test_calibration(self):
        mono = runpy.run_path(str(Path(__file__).parents[1] / "examples/signal/generate.py"))["probe"]
        for bands, source, cue, sheet in [
                (TONES, probe(TONES), "BGM_EVENT_998", "BGM_EVENT_998"),
                (MULTI, probe(MULTI), "BGM_EVENT_998", "BGM_EVENT_998"),
                (((880,), (880,)), mono(880, 1), "98_switchtest", "SE_98")]:
            with self.subTest(bands=bands):
                buf = BytesIO()
                with wave.open(buf, "wb") as w:
                    w.setparams((2, 2, 44100, 0, "NONE", ""))
                    w.writeframes(source)
                direct = story_sound.encode(buf.getvalue())
                cpk = story_sound.pack(Blank, cue, sheet, buf.getvalue())
                packed = extract(cpk)
                self.assertEqual(direct, packed)
                self.assertEqual(struct.unpack_from(">f", cpk, 4143)[0], 1.0)
                self.assertEqual(cpk[5200:5228], cpk[12288:12316])
                awb = cpk[12288:12288+32+len(packed)]
                self.assertEqual(cpk[5300:5316], hashlib.md5(awb, usedforsecurity=False).digest())
                self.assertEqual(cpk[4436:4442], bytes.fromhex("02010201ac44"))
                self.assertEqual(struct.unpack_from(">IH", cpk, 4442), (len(source)//4, 65535))
                self.assertEqual(struct.unpack_from(">I", cpk, 4645)[0], len(source)*1000//176400)
                check_stream(packed, source, bands)
                for invalid in (packed[:-1], packed[:45]+b"\x01"+packed[46:]):
                    with self.assertRaises(ValueError):
                        story_sound.sample_count(invalid)
                with self.assertRaises(ValueError):
                    extract(cpk[:12320] + packed[:-1])


if __name__ == "__main__":
    unittest.main()
