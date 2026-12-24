"""Offline-only ADX calibration gate. Never open an audio device."""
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


def check_stream(adx, reference, hz):
    raw = subprocess.run(["ffmpeg", "-v", "error", "-xerror", "-f", "adx",
                          "-i", "pipe:0", "-f", "s16le", "pipe:1"],
                         input=adx, check=True, capture_output=True, timeout=15).stdout
    pcm, source = array("h", raw), array("h", reference)
    if sys.byteorder != "little":
        pcm.byteswap()
        source.byteswap()
    if not pcm or len(pcm) % 2 or pcm[::2] != pcm[1::2]:
        raise ValueError("expected dual mono")
    duration = len(pcm) / 88200
    peak = 20 * log10(max(map(abs, pcm)) / 32768)
    clips = sum(x in (-32768, 32767) for x in pcm)
    signal = sum(x*x for x in source)
    noise = sum((x-y)**2 for x, y in zip(source, pcm)) + sum(x*x for x in source[len(pcm):])
    snr = 10 * log10(signal / max(noise, 1))
    freq = spectrum(pcm[::2], 44100)
    metrics = dict(seconds=duration, peak_dbfs=peak, clips=clips, hz=freq, snr_db=snr)
    if not (-15 <= peak <= -9 and clips == 0 and snr >= 25
            and abs(duration - len(source)/88200) <= .15 and abs(freq - hz) <= 5):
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
        struct.pack_into(">f", buf, 4631, 1.0)
        buf[5000:5008] = bytes.fromhex("ffff02010202ac44")
        buf[5500:5513] = b"template_name"
        return buf, b"template_name", start, size, dict(
            wave=5000, cue=5100, header=5200, hash=5300, name=5500)


class SoundTests(unittest.TestCase):
    def test_calibration(self):
        probe = runpy.run_path(str(Path(__file__).parents[1] / "examples/signal/generate.py"))["probe"]
        for hz, seconds, cue, sheet in [(440, 4, "BGM_EVENT_998", "BGM_EVENT_998"),
                                        (880, 1, "98_switchtest", "SE_98")]:
            with self.subTest(hz=hz):
                source = probe(hz, seconds)
                self.assertEqual(len(source), seconds * 44100 * 4)
                buf = BytesIO()
                with wave.open(buf, "wb") as w:
                    w.setparams((2, 2, 44100, 0, "NONE", ""))
                    w.writeframes(source)
                direct = story_sound.encode(buf.getvalue())
                cpk = story_sound.pack(Blank, cue, sheet, buf.getvalue())
                packed = extract(cpk)
                self.assertEqual(direct, packed)
                self.assertEqual(struct.unpack_from(">f", cpk, 4631)[0], 1 / 128)
                self.assertEqual(cpk[5200:5228], cpk[12288:12316])
                awb = cpk[12288:12288+32+len(packed)]
                self.assertEqual(cpk[5300:5316], hashlib.md5(awb, usedforsecurity=False).digest())
                self.assertEqual(cpk[5002:5008], bytes.fromhex("00010201ac44"))
                self.assertEqual(cpk[5008:5012], packed[12:16])
                for stream in (direct, packed):
                    check_stream(stream, source, hz)
                with self.assertRaises(ValueError):
                    extract(cpk[:12320] + packed[:-1])


if __name__ == "__main__":
    unittest.main()
