import unittest

import numpy as np

from check_loopback import measure
from story_probe import MULTI, TONES


def capture(bands):
    data = np.zeros((48000*5, 2))
    time = np.arange(48000*4)/48000
    for i, tones in enumerate(bands):
        x = sum(np.sin(2*np.pi*f*time) for f in tones)
        data[:len(time), i] = x * 10**(-12/20)/np.max(np.abs(x))
    return data


class LoopbackTests(unittest.TestCase):
    def test_probes(self):
        for bands in (TONES, MULTI):
            self.assertFalse(measure(capture(bands), bands, -12, 4)["failures"])

    def test_distortions(self):
        clean = capture(TONES)
        for signal in (clean[:, ::-1], clean + .1*clean[:, ::-1],
                       clean * [1, .75], np.clip(clean, -.2, .2),
                       clean * 4, clean / 128):
            self.assertTrue(measure(signal, TONES, -12, 4)["failures"])
        with self.assertRaises(ValueError):
            measure(clean * 0, TONES, -12, 4)
        self.assertIn("stop or duration", measure(clean, TONES, -12, 3)["failures"])

    def test_transient(self):
        signal = capture(MULTI)
        signal[98765, 1] += .12
        self.assertIn("noise 1", measure(signal, MULTI, -12, 4)["failures"])
        signal[48000:51000, 0] = 0
        self.assertIn("dropout 0", measure(signal, MULTI, -12, 4)["failures"])


if __name__ == "__main__":
    unittest.main()
