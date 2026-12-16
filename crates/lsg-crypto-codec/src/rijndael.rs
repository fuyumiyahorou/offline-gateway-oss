//! Rijndael with Nb=8, Nk=8, Nr=14. AES instructions cannot implement this block size.
use anyhow::{Result, ensure};
const fn mul(mut a: u8, mut b: u8) -> u8 {
    let mut r = 0;
    let mut i = 0;
    while i < 8 {
        if b & 1 != 0 {
            r ^= a;
        }
        a = (a << 1) ^ if a & 128 != 0 { 27 } else { 0 };
        b >>= 1;
        i += 1;
    }
    r
}
const fn boxes() -> ([u8; 256], [u8; 256]) {
    let mut s = [0; 256];
    let mut inv = [0; 256];
    let mut n = 0;
    while n < 256 {
        let mut p = 1;
        let mut j = 0;
        while j < 254 {
            p = mul(p, n as u8);
            j += 1;
        }
        if n == 0 {
            p = 0;
        }
        let v = p ^ p.rotate_left(1) ^ p.rotate_left(2) ^ p.rotate_left(3) ^ p.rotate_left(4) ^ 99;
        s[n] = v;
        inv[v as usize] = n as u8;
        n += 1;
    }
    (s, inv)
}
const S: [u8; 256] = boxes().0;
const I: [u8; 256] = boxes().1;
pub struct Rijndael256 {
    keys: [[u8; 32]; 15],
}
impl Rijndael256 {
    pub fn new(key: &[u8; 32]) -> Self {
        let mut w = [[0u8; 4]; 120];
        for (word, bytes) in w.iter_mut().zip(key.as_chunks::<4>().0.iter()) {
            word.copy_from_slice(bytes);
        }
        let mut rc = 1;
        for n in 8..120 {
            let mut t = w[n - 1];
            if n % 8 == 0 {
                t.rotate_left(1);
                for x in &mut t {
                    *x = S[*x as usize];
                }
                t[0] ^= rc;
                rc = mul(rc, 2);
            } else if n % 8 == 4 {
                for x in &mut t {
                    *x = S[*x as usize];
                }
            }
            for (j, x) in t.iter().enumerate() {
                w[n][j] = w[n - 8][j] ^ x;
            }
        }
        let mut keys = [[0; 32]; 15];
        for r in 0..15 {
            for c in 0..8 {
                keys[r][4 * c..4 * c + 4].copy_from_slice(&w[r * 8 + c]);
            }
        }
        Self { keys }
    }
    fn add(&self, state: &mut [u8; 32], round: usize) {
        for (a, b) in state.iter_mut().zip(self.keys[round]) {
            *a ^= b;
        }
    }
    fn shift(state: &mut [u8; 32], inverse: bool) {
        let old = *state;
        for r in 0..4 {
            let shift = [0, 1, 3, 4][r];
            for c in 0..8 {
                state[4 * c + r] = old[4 * ((c + if inverse { 8 - shift } else { shift }) % 8) + r];
            }
        }
    }
    fn mix(state: &mut [u8; 32], inverse: bool) {
        let matrix = if inverse {
            [
                [14, 11, 13, 9],
                [9, 14, 11, 13],
                [13, 9, 14, 11],
                [11, 13, 9, 14],
            ]
        } else {
            [[2, 3, 1, 1], [1, 2, 3, 1], [1, 1, 2, 3], [3, 1, 1, 2]]
        };
        for col in state.as_chunks_mut::<4>().0.iter_mut() {
            let old = [col[0], col[1], col[2], col[3]];
            for r in 0..4 {
                col[r] = (0..4).fold(0, |v, c| v ^ mul(old[c], matrix[r][c]));
            }
        }
    }
    pub fn encrypt(&self, mut state: [u8; 32]) -> [u8; 32] {
        self.add(&mut state, 0);
        for r in 1..=14 {
            for x in &mut state {
                *x = S[*x as usize];
            }
            Self::shift(&mut state, false);
            if r != 14 {
                Self::mix(&mut state, false);
            }
            self.add(&mut state, r);
        }
        state
    }
    pub fn decrypt(&self, mut state: [u8; 32]) -> [u8; 32] {
        self.add(&mut state, 14);
        for r in (0..14).rev() {
            Self::shift(&mut state, true);
            for x in &mut state {
                *x = I[*x as usize];
            }
            self.add(&mut state, r);
            if r != 0 {
                Self::mix(&mut state, true);
            }
        }
        state
    }
}
pub fn cbc(data: &[u8], key: &[u8; 32], iv: &[u8; 32], encrypt: bool) -> Result<Vec<u8>> {
    ensure!(
        !data.is_empty() && data.len().is_multiple_of(32) && data.len() <= 256 * 1024 * 1024,
        "invalid CBC length"
    );
    let cipher = Rijndael256::new(key);
    let mut previous = *iv;
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.as_chunks::<32>().0.iter() {
        let block: [u8; 32] = *chunk;
        if encrypt {
            let mut x = block;
            for (a, b) in x.iter_mut().zip(previous) {
                *a ^= b;
            }
            previous = cipher.encrypt(x);
            out.extend_from_slice(&previous);
        } else {
            let mut x = cipher.decrypt(block);
            for (a, b) in x.iter_mut().zip(previous) {
                *a ^= b;
            }
            out.extend_from_slice(&x);
            previous = block;
        }
    }
    Ok(out)
}
pub fn pad(data: &[u8]) -> Vec<u8> {
    let n = 32 - data.len() % 32;
    let mut out = data.to_vec();
    out.extend(std::iter::repeat_n(n as u8, n));
    out
}
pub fn unpad(data: &[u8]) -> Result<&[u8]> {
    let n = usize::from(
        *data
            .last()
            .ok_or_else(|| anyhow::anyhow!("empty padding"))?,
    );
    ensure!(
        n > 0 && n <= 32 && n <= data.len() && data[data.len() - n..].iter().all(|&x| x == n as u8),
        "invalid PKCS7"
    );
    Ok(&data[..data.len() - n])
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_padding_lengths() {
        for n in 0..100 {
            let data = vec![42; n];
            assert_eq!(unpad(&pad(&data)).unwrap(), data);
        }
    }
    #[test]
    fn malformed() {
        assert!(unpad(&[0; 32]).is_err());
        assert!(unpad(&[33; 32]).is_err());
        assert!(cbc(&[0; 16], &[0; 32], &[0; 32], true).is_err());
    }
    #[test]
    fn block_roundtrip() {
        let c = Rijndael256::new(&[11; 32]);
        assert_eq!(c.decrypt(c.encrypt([37; 32])), [37; 32]);
    }
    #[test]
    fn python_golden_vectors() -> Result<()> {
        let vectors: serde_json::Value =
            serde_json::from_str(include_str!("../tests/protocol-vectors.json"))?;
        let decode = |s: &str| -> Result<Vec<u8>> {
            (0..s.len())
                .step_by(2)
                .map(|i| Ok(u8::from_str_radix(&s[i..i + 2], 16)?))
                .collect()
        };
        for case in vectors["cbc"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("vectors"))?
        {
            let k = decode(case["key"].as_str().unwrap())?;
            let iv = decode(case["iv"].as_str().unwrap())?;
            let plain = decode(case["plain"].as_str().unwrap())?;
            let cipher = decode(case["cipher"].as_str().unwrap())?;
            assert_eq!(
                cbc(
                    &plain,
                    k.as_slice().try_into()?,
                    iv.as_slice().try_into()?,
                    true
                )?,
                cipher
            );
            assert_eq!(
                cbc(
                    &cipher,
                    k.as_slice().try_into()?,
                    iv.as_slice().try_into()?,
                    false
                )?,
                plain
            );
        }
        Ok(())
    }
}
