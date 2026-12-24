"""Nonmusical channel and multitone diagnostics. No device access."""
from array import array
from math import cos, log10, sin, tau
import sys

TONES = ((440,), (880,))
MULTI = ((320, 740, 1540, 3860), (460, 1020, 2180, 4820))


def probe(bands):
    channels = []
    for tones in bands:
        period = [sum(sin(tau*f*i/44100) for f in tones) for i in range(2205)]
        gain = 32768 * 10**(-12/20) / max(map(abs, period))
        channels.append([round(x*gain) for x in period])
    pcm = array("h", (x for pair in zip(*channels) for x in pair)) * 80
    if sys.byteorder != "little":
        pcm.byteswap()
    return pcm.tobytes()


def analyze(pcm, rate, bands):
    """Measure each 0.05 s window, including uncorrelated energy and transients."""
    n = rate // 20
    if len(pcm) != 160*n or rate % 20:
        raise ValueError("expected exactly 4 s of stereo")
    result = []
    for channel, tones in enumerate(bands):
        basis = [[fn(tau*f*i/rate) for i in range(n)] for f in tones for fn in (sin, cos)]
        windows = []
        for j in range(80):
            data = pcm[2*j*n+channel:2*(j+1)*n:2]
            amps = [2*sum(x*y for x, y in zip(data, v))/n for v in basis]
            pred = [sum(a*x for a, x in zip(amps, row)) for row in zip(*basis)]
            errors = [x-y for x, y in zip(data, pred)]
            energy = sum(x*x for x in data)
            if not energy:
                raise ValueError("silent channel or dropout")
            levels = [abs(complex(a, b)) for a, b in zip(amps[::2], amps[1::2])]
            windows.append((10*log10(energy/max(1e-30, sum(x*x for x in errors))),
                            max(map(abs, errors))/(energy/n)**.5, levels))
        result.append(dict(worst_snr_db=min(w[0] for w in windows),
                           max_error_rms=max(w[1] for w in windows),
                           min_amplitude=min(min(w[2]) for w in windows),
                           max_amplitude=max(max(w[2]) for w in windows)))
    return result
