"""Check a 48 kHz stereo process capture against a known probe and monitoring gain."""
import argparse
import json
import wave

import numpy as np

from story_probe import MULTI, TONES


def db(x):
    return 20*np.log10(np.maximum(1e-15, x))


def measure(samples, bands, expected_peak, stop):
    rate = 48000
    peak = np.abs(samples).max()
    active = np.flatnonzero(np.abs(samples).max(axis=1) > max(32/2**31, peak*.005))
    if not active.size:
        raise ValueError("no signal")
    start = active[0]
    end = active[-1]+1
    signal = samples[start:start+4*rate]
    if len(signal) != 4*rate or len(samples)-end < rate//2:
        raise ValueError("short capture or missing quiet tail")
    failures = []
    def check(ok, name):
        if not ok:
            failures.append(name)

    levels = db(np.sqrt(np.mean(signal**2, axis=0)))
    clips = int(np.count_nonzero(np.abs(samples) >= 1-2**-31))
    check(clips == 0 and -110 < expected_peak < -3 and abs(db(peak)-expected_peak) <= 3
          and db(peak) < -3, "peak")
    check(abs(levels[0]-levels[1]) < (0.5 if bands == TONES else 2), "balance")
    check(end/rate <= stop+.25 and end >= start+rate*3.98, "stop or duration")
    check(np.max(np.abs(samples[-rate//2:])) <= 32/2**31, "tail")
    channels = []
    for i, tones in enumerate(bands):
        channel = signal[:, i]
        plateau = np.mean(np.abs(channel) > np.max(np.abs(channel))*.99)
        dominant = np.argmax(np.abs(np.fft.rfft(channel)))/4
        check(plateau < .15 and min(abs(dominant-f) for f in tones) <= 1, f"shape {i}")
        frames = channel.reshape(80, 2400)
        spectrum = np.fft.rfft(frames)
        keep = np.array(tones)//20
        wanted = np.abs(spectrum[:, keep])
        leak = np.abs(spectrum[:, np.array(bands[1-i])//20])
        rejection = db(wanted.min(axis=1)/np.maximum(leak.max(axis=1), 1e-15))
        spectrum[:, keep] = 0
        residue = np.fft.irfft(spectrum)
        rms = np.sqrt(np.mean(frames**2, axis=1))
        snr = db(rms/np.maximum(np.sqrt(np.mean(residue**2, axis=1)), 1e-15))
        transient = np.max(np.abs(residue)/np.maximum(rms[:, None], 1e-15))
        check(rejection.min() >= 35, f"channel separation {i}")
        check(snr.min() >= 25 and transient < .35, f"noise {i}")
        check(db(wanted.min()/max(wanted.max(), 1e-15)) >= -2, f"dropout {i}")
        channels.append(dict(hz=float(dominant), plateau=float(plateau),
                             rejection_db=float(rejection.min()), worst_snr_db=float(snr.min()),
                             max_residual_rms=float(transient)))
    return dict(start_s=start/rate, end_s=end/rate, peak_dbfs=db(peak), clips=clips,
                rms_dbfs=levels.tolist(), channels=channels, failures=failures)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture")
    parser.add_argument("--multi", action="store_true")
    parser.add_argument("--expected-peak", type=float, required=True)
    parser.add_argument("--stop", type=float, required=True, help="stop or natural end in capture seconds")
    args = parser.parse_args()
    with wave.open(args.capture) as f:
        if (f.getnchannels(), f.getsampwidth(), f.getframerate()) != (2, 4, 48000):
            parser.error("expected stereo signed PCM32 at 48000 Hz")
        data = np.frombuffer(f.readframes(f.getnframes()), "<i4").reshape(-1, 2)/2**31
    try:
        report = measure(data, MULTI if args.multi else TONES, args.expected_peak, args.stop)
    except ValueError as e:
        report = {"failures": [str(e)]}
    print(json.dumps(report, indent=2))
    raise SystemExit(bool(report["failures"]))
