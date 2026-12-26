"""Offline-only HCA calibration gate. Never open an audio device."""
from array import array
from cmath import exp
from contextlib import redirect_stderr, redirect_stdout
import hashlib
from io import BytesIO
import io
import json
from math import log10, sin, tau
from pathlib import Path
import runpy
import struct
import subprocess
import sys
import tempfile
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
        def table(pos, columns, table_size):
            names = bytearray()
            row = 24 + 5*len(columns)
            values = bytearray()
            for i, (key, kind, value) in enumerate(columns):
                struct.pack_into(">BI", buf, pos+32+i*5, kind, len(names))
                names.extend(key.encode() + b"\0")
                values.extend(struct.pack({80: ">B", 82: ">H", 84: ">I", 88: ">f", 91: ">Q"}[kind], value))
            struct.pack_into(">4sIHHIIIHHI", buf, pos, b"@UTF", table_size,
                             1, row, row+len(values), 248, 0, len(columns), len(values), 1)
            offset = pos+8+row
            buf[offset:offset+len(values+names)] = values+names

        table(4096, [("AcbVolume", 88, 1.), ("WaveformTable", 91, 256),
                     ("CueTable", 91, (256 << 32) + 256),
                     ("StreamAwbAfs2Header", 91, (512 << 32) + 284),
                     ("StreamAwbHash", 91, (1024 << 32) + 272),
                     ("SeqCommandTable", 91, (1792 << 32) + 284)], 6456)
        table(4352, [("MemoryAwbId", 82, 65535), ("EncodeType", 80, 2),
                     ("Streaming", 80, 1), ("NumChannels", 80, 2), ("LoopFlag", 80, 2),
                     ("SamplingRate", 82, 44100), ("NumSamples", 84, 0),
                     ("ExtensionData", 82, 0), ("StreamAwbPortNo", 82, 0), ("StreamAwbId", 82, 0)], 248)
        table(4608, [("Length", 84, 0)], 248)
        table(4864, [("Header", 91, 28)], 276)
        table(5376, [("Hash", 91, 16)], 264)
        table(6144, [("Command", 91, 19)], 284)
        buf[6400:6419] = bytes.fromhex("00410400000000005702003c006f0400002710")
        buf[5800:5813] = b"template_name"
        return buf, b"template_name", start, size, dict(header=5200, hash=5300, name=5800)


class SoundTests(unittest.TestCase):
    def test_fixed_width_expanded_reserved_names_pack(self):
        key = story_sound.HcaKey(0x0123456789ABCDEF)
        wav = BytesIO()
        with wave.open(wav, "wb") as writer:
            writer.setparams((2, 2, 44100, 0, "NONE", ""))
            writer.writeframes(probe(TONES))
        source = wav.getvalue()
        for cue, sheet in (("BGM_EVENT_A00", "BGM_EVENT_A00"),
                           ("AA_switchtest", "SE_AA")):
            with self.subTest(cue=cue):
                cpk = story_sound.pack(Blank, cue, sheet, source, hca_key=key)
                self.assertIn(cue.encode(), cpk[:14336])
                self.assertGreater(story_sound.sample_count(extract(cpk)), 0)

    def test_fictional_long_loop_expands_cpk(self):
        # Generated signal and fictional key: exercise long stream, loop and gain together.
        rate = 44100
        frames = 15 * rate
        source = b"".join(struct.pack("<hh", round(28000 * sin(tau * 220 * i / rate)),
                                      round(28000 * sin(tau * 330 * i / rate)))
                          for i in range(frames))
        wav = BytesIO()
        with wave.open(wav, "wb") as writer:
            writer.setparams((2, 2, rate, 0, "NONE", ""))
            writer.writeframes(source)
        start, end = rate, 12 * rate
        key = story_sound.HcaKey(0x0123456789ABCDEF)
        cpk = story_sound.pack(Blank, "BGM_EVENT_998", "BGM_EVENT_998",
                               wav.getvalue(), hca_key=key, input_gain=0.9,
                               loop_start=start, loop_end=end)
        audio = extract(cpk)  # Independent TOC/AWB row reader in this test module.
        self.assertGreater(len(audio), Blank.audio_layout()[3] - 32)
        count, points = story_sound.hca_details(audio)
        self.assertEqual(points, (start, end))
        self.assertTrue(end <= count < end + 1024)
        header_size = int.from_bytes(audio[6:8], "big")
        self.assertGreater(header_size, 96)
        self.assertEqual(audio[40:44], b"loop")
        self.assertEqual(audio[60:62], b"\0\x38")
        first, last, before, after = struct.unpack_from(">IIHH", audio, 44)
        delay = int.from_bytes(audio[20:22], "big")
        self.assertEqual((first * 1024 + before - delay,
                          (last + 1) * 1024 - after - delay), (start, end))
        awb_end = 12288 + 32 + len(audio)
        etoc = (awb_end + 2047) // 2048 * 2048
        self.assertEqual(cpk[etoc:etoc+4], b"ETOC")
        self.assertEqual(int.from_bytes(cpk[308:316], "big"), etoc)
        self.assertEqual(int.from_bytes(cpk[284:292], "big"), etoc - 4096)
        self.assertEqual(int.from_bytes(cpk[2167:2171], "big"), 32 + len(audio))
        self.assertEqual(int.from_bytes(cpk[2171:2175], "big"), 32 + len(audio))
        wave_pos, _ = story_sound.blob(cpk, 4096, "WaveformTable")
        columns = story_sound.fields(cpk, wave_pos)
        self.assertEqual(cpk[columns["LoopFlag"][0]], 1)
        self.assertEqual(struct.unpack_from(">I", cpk, columns["NumSamples"][0])[0], count)
        master = 0x0123456789ABCDEF
        result = subprocess.run(["ffmpeg", "-v", "error", "-xerror",
                                 "-hca_lowkey", str(master & 0xffffffff),
                                 "-hca_highkey", str(master >> 32),
                                 "-f", "hca", "-i", "pipe:0", "-f", "s16le", "pipe:1"],
                                input=audio, capture_output=True, timeout=30)
        self.assertEqual(result.returncode, 0, "fictional loop HCA decode failed")
        pcm = array("h", result.stdout)
        self.assertEqual(sum(value in (-32768, 32767) for value in pcm), 0)

    def test_bgm_attenuation(self):
        self.assertEqual(story_sound.input_level(0.9), 0.9)
        for db in (-96, -20, -8, -6, 0):
            scale = story_sound.input_level(0.9, db)
            self.assertAlmostEqual(20 * log10(scale / 0.9), db)
        for db in (0.1, -97, float("nan"), float("inf"), "0"):
            with self.assertRaises(ValueError):
                story_sound.input_level(1, db)

    def test_layout(self):
        buf = Blank.audio_layout()[0]
        volume_pos, _ = story_sound.fields(buf, 4096)["AcbVolume"]
        struct.pack_into(">f", buf, volume_pos, .5)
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
                seq_pos, _ = story_sound.blob(cpk, 4096, "SeqCommandTable")
                cmd_pos, cmd_size = story_sound.blob(cpk, seq_pos, "Command")
                self.assertEqual((cmd_size, cpk[cmd_pos:cmd_pos+cmd_size]),
                                 (19, bytes.fromhex("00410400000000005702003c006f0400002710")))
                root = story_sound.fields(cpk, 4096)
                volume_pos, _ = root["AcbVolume"]
                self.assertEqual(struct.unpack_from(">f", cpk, volume_pos)[0], 1.0)
                header_pos, hash_pos = story_sound.embedded_awb_fields(cpk)
                self.assertEqual((header_pos, hash_pos), (5120, 5632))
                self.assertEqual(cpk[header_pos:header_pos+28], cpk[12288:12316])
                awb = cpk[12288:12288+32+len(packed)]
                self.assertEqual(cpk[hash_pos:hash_pos+16], hashlib.md5(awb, usedforsecurity=False).digest())
                self.assertNotEqual(cpk[5200:5228], cpk[12288:12316])
                self.assertNotEqual(cpk[5300:5316], hashlib.md5(awb, usedforsecurity=False).digest())
                wave_pos, _ = story_sound.blob(cpk, 4096, "WaveformTable")
                wave_fields = story_sound.fields(cpk, wave_pos)
                self.assertEqual(cpk[wave_fields["EncodeType"][0]], 2)
                self.assertEqual(struct.unpack_from(">I", cpk, wave_fields["NumSamples"][0])[0], len(source)//4)
                self.assertEqual(struct.unpack_from(">H", cpk, wave_fields["ExtensionData"][0])[0], 65535)
                cue_pos, _ = story_sound.blob(cpk, 4096, "CueTable")
                self.assertEqual(struct.unpack_from(">I", cpk, story_sound.fields(cpk, cue_pos)["Length"][0])[0],
                                 len(source)*1000//176400)
                check_stream(packed, source, bands)
                for invalid in (packed[:-1], packed[:45]+b"\x01"+packed[46:]):
                    with self.assertRaises(ValueError):
                        story_sound.sample_count(invalid)
                with self.assertRaises(ValueError):
                    extract(cpk[:12320] + packed[:-1])

    def test_byo_cipher56_and_subkey(self):
        # Fictional test material. No client or resource key is bundled.
        test_master = "0123456789ABCDEF"
        test_subkey = "1234"
        with tempfile.TemporaryDirectory() as tmp:
            key_file = Path(tmp) / "key.json"
            key_file.write_text(json.dumps({"key": test_master, "subkey": test_subkey}), "utf8")
            key = story_sound.load_hca_key(key_file, environ={})
            self.assertNotIn(test_master, repr(key))
            self.assertEqual(key.subkey, 0x1234)
            self.assertIsNone(story_sound.load_hca_key(environ={}))
            with self.assertRaisesRegex(ValueError, "outside the repository"):
                story_sound.load_hca_key(Path(story_sound.__file__), environ={})
            self.assertEqual(story_sound.load_hca_key(environ={
                "LSG_BYO_HCA_KEY": "0x" + test_master,
                "LSG_BYO_HCA_SUBKEY": test_subkey}).effective_hex(), key.effective_hex())
            without_subkey = story_sound.load_hca_key(environ={"LSG_BYO_HCA_KEY": test_master})
            self.assertEqual(without_subkey.subkey, 0)
            self.assertEqual(without_subkey.effective_hex(), test_master)
            with self.assertRaisesRegex(ValueError, "either"):
                story_sound.load_hca_key(key_file, environ={"LSG_BYO_HCA_KEY": test_master})
            with self.assertRaisesRegex(ValueError, "requires"):
                story_sound.load_hca_key(environ={"LSG_BYO_HCA_SUBKEY": test_subkey})

            source = probe(TONES)
            wav = BytesIO()
            with wave.open(wav, "wb") as writer:
                writer.setparams((2, 2, 44100, 0, "NONE", ""))
                writer.writeframes(source)
            logs = io.StringIO()
            with redirect_stdout(logs), redirect_stderr(logs):
                encrypted = story_sound.encode(wav.getvalue(), hca_key=key)
                cpk = story_sound.pack(Blank, "BGM_EVENT_998", "BGM_EVENT_998",
                                       wav.getvalue(), hca_key=key)
            self.assertNotIn(test_master, logs.getvalue())
            self.assertNotIn(key.effective_hex(), logs.getvalue())
            self.assertNotIn(test_master.encode(), encrypted)
            self.assertNotIn(test_master.encode(), cpk)
            self.assertEqual(encrypted[44:46], b"\0\x38")
            self.assertEqual(story_sound.sample_count(encrypted), 176400)
            no_subkey_audio = story_sound.encode(wav.getvalue(), hca_key=without_subkey)
            self.assertEqual(no_subkey_audio[44:46], b"\0\x38")
            self.assertEqual(story_sound.sample_count(no_subkey_audio), 176400)
            self.assertEqual(extract(cpk), encrypted)
            sequence_pos, _ = story_sound.blob(cpk, 4096, "SeqCommandTable")
            command_pos, command_size = story_sound.blob(cpk, sequence_pos, "Command")
            self.assertEqual(command_size, 7)
            self.assertEqual(cpk[command_pos:command_pos+command_size],
                             bytes.fromhex("006f0400002710"))
            original = Blank.audio_layout()[0]
            story_sound.normalize_byo_bgm_sequence(original)
            with self.assertRaisesRegex(ValueError, "Sequence command"):
                story_sound.normalize_byo_bgm_sequence(original)
            self.assertEqual(cpk[12288+14:12288+16], bytes.fromhex("3412"))
            header_pos, hash_pos = story_sound.embedded_awb_fields(cpk)
            self.assertEqual(cpk[header_pos:header_pos+28], cpk[12288:12288+28])
            self.assertEqual(cpk[hash_pos:hash_pos+16],
                             hashlib.md5(cpk[12288:12288+32+len(encrypted)],
                                         usedforsecurity=False).digest())
            altered = bytearray(encrypted)
            altered[96+40] ^= 1
            with self.assertRaises(ValueError):
                story_sound.sample_count(altered)

            master = int(test_master, 16)
            result = subprocess.run(["ffmpeg", "-v", "error", "-xerror",
                                     "-hca_lowkey", str(master & 0xffffffff),
                                     "-hca_highkey", str(master >> 32),
                                     "-hca_subkey", str(key.subkey),
                                     "-f", "hca", "-i", "pipe:0", "-f", "s16le", "pipe:1"],
                                    input=encrypted, capture_output=True, timeout=20)
            self.assertEqual(result.returncode, 0, "independent HCA decode failed")
            self.assertNotIn(test_master.encode(), result.stdout + result.stderr)
            pcm = array("h", result.stdout)
            original = array("h", source)
            if sys.byteorder != "little":
                pcm.byteswap()
                original.byteswap()
            if len(pcm) == 173 * 1024 * 2:
                pcm = pcm[128*2:128*2+176400*2]
            self.assertEqual(len(pcm), len(original))
            self.assertEqual(sum(x in (-32768, 32767) for x in pcm), 0)
            for channel in (0, 1):
                actual = pcm[channel::2]
                expected = original[channel::2]
                sign = 1 if sum(x*y for x, y in zip(actual, expected)) > 0 else -1
                energy = sum(x*x for x in expected)
                noise = sum((x-sign*y)**2 for x, y in zip(actual, expected))
                self.assertGreater(10 * log10(energy / max(noise, 1)), 60)

    def test_standard_adx_v3_fallback(self):
        source = probe(TONES)
        wav = BytesIO()
        with wave.open(wav, "wb") as writer:
            writer.setparams((2, 2, 44100, 0, "NONE", ""))
            writer.writeframes(source)
        direct = story_sound.encode_adx(wav.getvalue())
        self.assertEqual(direct[:8], bytes.fromhex("8000002003120402"))
        self.assertEqual(direct[18], 3)
        cpk = story_sound.pack(Blank, "BGM_EVENT_998", "BGM_EVENT_998",
                               wav.getvalue(), audio_codec="adx", acb_volume=0.02)
        self.assertEqual(extract(cpk), direct)
        seq_pos, _ = story_sound.blob(cpk, 4096, "SeqCommandTable")
        _, cmd_size = story_sound.blob(cpk, seq_pos, "Command")
        self.assertEqual(cmd_size, 19)
        self.assertEqual(cpk[12288+14:12288+16], b"\0\0")
        root = story_sound.fields(cpk, 4096)
        self.assertAlmostEqual(struct.unpack_from(">f", cpk, root["AcbVolume"][0])[0], .02)
        wave_pos, _ = story_sound.blob(cpk, 4096, "WaveformTable")
        waveform = story_sound.fields(cpk, wave_pos)
        self.assertEqual(cpk[waveform["EncodeType"][0]], 0)
        self.assertEqual(struct.unpack_from(">I", cpk, waveform["NumSamples"][0])[0],
                         story_sound.adx_sample_count(direct))
        self.assertNotEqual(cpk[5200:5228], cpk[12288:12316])


if __name__ == "__main__":
    unittest.main()
