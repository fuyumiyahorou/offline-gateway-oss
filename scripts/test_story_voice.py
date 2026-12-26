"""Generated mono tones and a fictional key exercise multi-stream packaging."""
from array import array
from io import BytesIO
from math import pi, sin
import struct
import unittest
import wave

import story_sound


def utf(columns, rows, extra_strings=()):
    widths = story_sound._UTF_WIDTH
    names = bytearray()
    definitions = bytearray()
    for name, kind in columns:
        definitions.extend(struct.pack(">BI", 0x50 | kind, len(names)))
        names.extend(name.encode() + b"\0")
    strings = bytearray(names)
    for text in extra_strings:
        strings.extend(text + b"\0")
    payload = bytearray()
    values = bytearray()
    for row in rows:
        for name, kind in columns:
            item = row[name]
            if kind == 11:
                values.extend(struct.pack(">II", len(payload), len(item)))
                payload.extend(item)
            elif kind == 10:
                values.extend(struct.pack(">I", len(strings)))
                strings.extend(item.encode() + b"\0")
            elif kind == 8:
                values.extend(struct.pack(">f", item))
            else:
                values.extend(item.to_bytes(widths[kind], "big"))
    width = sum(widths[kind] for _, kind in columns)
    row_at = 24 + len(columns)*5
    strings_at = row_at + len(values)
    payload_at = strings_at + len(strings)
    header = struct.pack(">4sIHHIIIHHI", b"@UTF", payload_at+len(payload), 1,
                         row_at, strings_at, payload_at, 0, len(columns), width, len(rows))
    return header + definitions + values + strings + payload


def voice_template(count):
    old = b"Servants_800000"
    cues = utf([("CueId", 4), ("ReferenceType", 0), ("ReferenceIndex", 2),
                ("Length", 4)],
               [{"CueId": i, "ReferenceType": 3, "ReferenceIndex": i,
                 "Length": 0} for i in range(count)])
    names = utf([("CueIndex", 2), ("CueName", 10)],
                [{"CueIndex": i, "CueName": f"0_B{i:03d}"} for i in range(count)])
    waves = utf([("NumChannels", 0), ("StreamAwbId", 2),
                 ("NumSamples", 4), ("LoopFlag", 0)],
                [{"NumChannels": 1, "StreamAwbId": i,
                  "NumSamples": 0, "LoopFlag": 1} for i in range(count)])
    sequences = utf([("NumTracks", 2), ("TrackIndex", 11)],
                    [{"NumTracks": 1, "TrackIndex": i.to_bytes(2, "big")}
                     for i in range(count)])
    tracks = utf([("EventIndex", 2)], [{"EventIndex": i} for i in range(count)])
    events = utf([("Command", 11)],
                 [{"Command": bytes(5) + i.to_bytes(2, "big") + bytes(3)}
                  for i in range(count)])
    synths = utf([("ReferenceItems", 11)],
                 [{"ReferenceItems": b"\0\1" + i.to_bytes(2, "big")}
                  for i in range(count)])
    header_size = 16 + count*2 + (count+1)*4 + 2
    awb_header = utf([("Header", 11)], [{"Header": bytes(header_size)}])
    awb_hash = utf([("Hash", 11)], [{"Hash": bytes(16)}])
    acb = utf([("AcbVolume", 8), ("CueTable", 11), ("CueNameTable", 11),
               ("WaveformTable", 11), ("SequenceTable", 11),
               ("TrackTable", 11), ("TrackEventTable", 11), ("SynthTable", 11),
               ("StreamAwbAfs2Header", 11), ("StreamAwbHash", 11)],
              [{"AcbVolume": 1.0, "CueTable": cues, "CueNameTable": names,
                "WaveformTable": waves, "SequenceTable": sequences,
                "TrackTable": tracks, "TrackEventTable": events,
                "SynthTable": synths, "StreamAwbAfs2Header": awb_header,
                "StreamAwbHash": awb_hash}], [old])
    acb_start, acb_size, awb_start, awb_size = 4096, 8192, 14336, 4096
    if len(acb) > acb_size:
        raise ValueError("fictional ACB too large")
    out = bytearray(awb_start + awb_size + 4)
    out[:4], out[2048:2052], out[-4:] = b"CPK ", b"TOC ", b"ETOC"
    out[acb_start:acb_start+len(acb)] = acb
    out[awb_start:awb_start+4] = b"AFS2"
    for pos, width, value in [
        (2167, 4, awb_size), (2171, 4, awb_size),
        (324, 8, 2*(acb_size+awb_size)), (332, 8, 2*(acb_size+awb_size)),
        (284, 8, awb_start+awb_size-4096), (308, 8, awb_start+awb_size)]:
        out[pos:pos+width] = value.to_bytes(width, "big")
    return out, old, acb_start, acb_size, awb_start, awb_size


def tone(frequency):
    pcm = array("h", (round(9000*sin(2*pi*frequency*i/44100))
                      for i in range(4410)))
    buf = BytesIO()
    with wave.open(buf, "wb") as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(44100)
        wav.writeframes(pcm.tobytes())
    return buf.getvalue()


class FictionalProvider:
    @staticmethod
    def voice_layout(count):
        return voice_template(count)


class BrokenGraphProvider:
    @staticmethod
    def voice_layout(count):
        layout = voice_template(count)
        buf = layout[0]
        root = story_sound.VoiceUtf(buf, layout[2])
        sequence = root.child("SequenceTable")
        pos, _ = sequence.blob("TrackIndex", 1)
        buf[pos:pos+2] = (0).to_bytes(2, "big")
        return layout


class VoiceTests(unittest.TestCase):
    def test_pads_sparse_provider_capacity_with_generated_silence(self):
        key = story_sound.HcaKey(0x0123456789ABCDEF, 0x1234)
        voices = [(f"0_B{i:03d}", tone(330+i*110), 0.8) for i in range(2)]
        cpk = story_sound.pack_voices(FictionalProvider, "Servants_900123",
                                      voices, hca_key=key, template_count=4)
        root = story_sound.VoiceUtf(bytearray(cpk[4096:4096+8192]), 0)
        names, waves = root.child("CueNameTable"), root.child("WaveformTable")
        self.assertEqual(names.count, 4)
        self.assertEqual(names.string(names.value("CueName", 3, 10)), "0_B003")
        self.assertGreater(waves.value("NumSamples", 3, 4), 0)
        self.assertEqual(struct.unpack_from("<I", cpk, 14336+8)[0], 4)

    def test_rejects_broken_sequence_mapping(self):
        key = story_sound.HcaKey(0x0123456789ABCDEF, 0x1234)
        voices = [(f"0_B{i:03d}", tone(330+i*110), 0.8) for i in range(3)]
        with self.assertRaisesRegex(ValueError, "sequence track"):
            story_sound.pack_voices(BrokenGraphProvider, "Servants_900123",
                                    voices, hca_key=key)

    def test_three_generated_cues_in_one_expanded_cpk(self):
        key = story_sound.HcaKey(0x0123456789ABCDEF, 0x1234)
        voices = [(f"0_B{i:03d}", tone(330+i*110), 0.8) for i in range(3)]
        cpk = story_sound.pack_voices(FictionalProvider, "Servants_900123",
                                      voices, hca_key=key)
        acb = bytearray(cpk[4096:4096+8192])
        root = story_sound.VoiceUtf(acb, 0)
        names, waves = root.child("CueNameTable"), root.child("WaveformTable")
        self.assertEqual(names.count, 3)
        for i in range(3):
            cue = names.string(names.value("CueName", i, 10))
            self.assertEqual(cue, f"0_B{i:03d}")
            self.assertEqual(waves.value("NumChannels", i, 0), 1)
            self.assertGreater(waves.value("NumSamples", i, 4), 0)
        awb = cpk[14336:]
        self.assertEqual(awb[:4], b"AFS2")
        self.assertEqual(struct.unpack_from("<I", awb, 8)[0], 3)
        self.assertGreater(len(cpk), len(voice_template(3)[0]))
        for i in range(3):
            start = struct.unpack_from("<I", awb, 22+i*4)[0]
            end = struct.unpack_from("<I", awb, 22+(i+1)*4)[0]
            stream = awb[start:end]
            self.assertEqual(stream[12:14], b"\1\0")
            self.assertEqual(stream[44:46], b"\0\x38")


if __name__ == "__main__":
    unittest.main()
