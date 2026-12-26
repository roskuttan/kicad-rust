//! The parts that calculate for ciphers: checksums (SHA), AES, long numbers (RSA) and curves (ECC). They
//! are done at once here, which on the real chip takes a few microseconds, for long numbers milliseconds.

use super::{Parts, base, carrier, source};
use crate::esp::space::Space;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use num_bigint::BigUint;

#[derive(Clone, Copy, Debug, Default)]
pub struct Ciphers {
    /// Blocks that the checksum still waits for, and whether it goes on with the one before.
    digest: Option<bool>,
    cipher: bool,
}

const DIGEST_START: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];
const SHORT_START: [u32; 8] = [
    0xC105_9ED8,
    0x367C_D507,
    0x3070_DD17,
    0xF70E_5939,
    0xFFC0_0B31,
    0x6858_1511,
    0x64F9_8FA7,
    0xBEFA_4FA4,
];
const OLD_START: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];

impl Parts {
    fn bytes(&self, at: u32, count: u32) -> Vec<u8> {
        (0..count.div_ceil(4)).flat_map(|k| self.get(at + k * 4).to_le_bytes()).collect()
    }

    pub(super) fn set_bytes(&mut self, at: u32, bytes: &[u8]) {
        for (k, part) in bytes.chunks(4).enumerate() {
            let mut word = [0; 4];
            word[..part.len()].copy_from_slice(part);
            self.set(at + k as u32 * 4, u32::from_le_bytes(word));
        }
    }

    // Checksums.

    pub(super) fn write_digest(&mut self, k: u32, value: u32, space: &mut Space) {
        let is_on = value != 0;
        match k {
            0x10 | 0x14 if is_on => {
                let text = self.bytes(base::DIGEST + 0x80, 64);
                self.digest(&text, k == 0x14);
            }
            0x1C | 0x20 if is_on => {
                self.ciphers.digest = Some(k == 0x20);
                self.try_digest(space);
            }
            0x24 => self.raise(source::DIGEST, false),
            0x10 | 0x14 | 0x18 | 0x1C | 0x20 => {}
            _ => self.set(base::DIGEST + k, value),
        }
    }

    fn digest(&mut self, text: &[u8], goes_on: bool) {
        let kind = self.get(base::DIGEST) & 7;
        let mut state = [0u32; 8];
        for (k, s) in state.iter_mut().enumerate() {
            *s = self.get(base::DIGEST + 0x40 + k as u32 * 4).swap_bytes();
        }
        if !goes_on {
            state = if kind == 1 { SHORT_START } else { DIGEST_START };
        }
        let blocks: Vec<_> = text.chunks_exact(64).map(|b| *GenericArray::from_slice(b)).collect();
        let mut length = if kind == 1 { 7 } else { 8 };
        if kind == 0 {
            let mut short = if goes_on {
                [state[0], state[1], state[2], state[3], state[4]]
            } else {
                OLD_START
            };
            sha1::compress(&mut short, &blocks);
            state[..5].copy_from_slice(&short);
            length = 5;
        } else {
            sha2::compress256(&mut state, &blocks);
            if kind == 1 {
                length = 8;
            }
        }
        for (k, s) in state.iter().enumerate().take(length) {
            self.set(base::DIGEST + 0x40 + k as u32 * 4, s.swap_bytes());
        }
    }

    pub(super) fn try_digest(&mut self, space: &mut Space) {
        let Some(goes_on) = self.ciphers.digest else { return };
        let count = self.get(base::DIGEST + 0x0C) as usize * 64;
        if let Some(text) = self.fetch(carrier::DIGEST, count, space) {
            self.ciphers.digest = None;
            self.digest(&text, goes_on);
            if self.has(base::DIGEST + 0x28, 0) {
                self.raise(source::DIGEST, true);
            }
        }
    }

    // AES.

    pub(super) fn write_cipher(&mut self, k: u32, value: u32, space: &mut Space) {
        match k {
            0x48 if value & 1 != 0 => {
                if self.has(base::CIPHER + 0x90, 0) {
                    self.ciphers.cipher = true;
                    self.set(base::CIPHER + 0x4C, 1);
                    self.try_cipher(space);
                } else {
                    let text = self.bytes(base::CIPHER + 0x20, 16);
                    let done = self.cipher_block(&text, self.decrypts());
                    self.set_bytes(base::CIPHER + 0x30, &done);
                }
            }
            0x48 | 0x4C => {}
            0xAC => self.raise(source::CIPHER, false),
            0xB8 => self.set(base::CIPHER + 0x4C, 0),
            _ => self.set(base::CIPHER + k, value),
        }
    }

    fn decrypts(&self) -> bool {
        self.has(base::CIPHER + 0x40, 2)
    }

    fn cipher_block(&self, text: &[u8], decrypts: bool) -> [u8; 16] {
        let is_long = self.has(base::CIPHER + 0x40, 1);
        let key = self.bytes(base::CIPHER, if is_long { 32 } else { 16 });
        let mut block = *GenericArray::from_slice(text);
        if is_long {
            let cipher = aes::Aes256::new(GenericArray::from_slice(&key));
            if decrypts {
                cipher.decrypt_block(&mut block)
            } else {
                cipher.encrypt_block(&mut block)
            }
        } else {
            let cipher = aes::Aes128::new(GenericArray::from_slice(&key));
            if decrypts {
                cipher.decrypt_block(&mut block)
            } else {
                cipher.encrypt_block(&mut block)
            }
        }
        block.into()
    }

    pub(super) fn try_cipher(&mut self, space: &mut Space) {
        if !self.ciphers.cipher {
            return;
        }
        let count = self.get(base::CIPHER + 0x98) as usize * 16;
        let Some(mut text) = self.fetch(carrier::CIPHER, count, space) else { return };
        self.ciphers.cipher = false;
        text.resize(count, 0);
        let (mode, decrypts) = (self.get(base::CIPHER + 0x94) & 7, self.decrypts());
        let mut state = self.bytes(base::CIPHER + 0x50, 16);
        let mix = |a: &[u8], b: &[u8]| -> Vec<u8> { a.iter().zip(b).map(|(a, b)| a ^ b).collect() };
        let mut all = Vec::with_capacity(count);
        for block in text.chunks_exact(16) {
            let done = match mode {
                0 => self.cipher_block(block, decrypts).to_vec(),
                1 if decrypts => {
                    let plain = mix(&self.cipher_block(block, true), &state);
                    state = block.to_vec();
                    plain
                }
                1 => {
                    state = self.cipher_block(&mix(block, &state), false).to_vec();
                    state.clone()
                }
                2 => {
                    state = self.cipher_block(&state, false).to_vec();
                    mix(block, &state)
                }
                3 => {
                    let done = mix(block, &self.cipher_block(&state, false));
                    // It counts in the last four bytes, or in all of them.
                    let from = if self.has(base::CIPHER + 0x9C, 0) { 0 } else { 12 };
                    for b in state[from..].iter_mut().rev() {
                        *b = b.wrapping_add(1);
                        if *b != 0 {
                            break;
                        }
                    }
                    done
                }
                4 => {
                    let mut done = Vec::new();
                    for byte in block {
                        let new = byte ^ self.cipher_block(&state, false)[0];
                        state.remove(0);
                        state.push(if decrypts { *byte } else { new });
                        done.push(new);
                    }
                    done
                }
                _ => {
                    let done = mix(block, &self.cipher_block(&state, false));
                    state = if decrypts { block.to_vec() } else { done.clone() };
                    done
                }
            };
            all.extend(done);
        }
        self.set_bytes(base::CIPHER + 0x50, &state);
        self.deliver(carrier::CIPHER, &all, true, space);
        self.set(base::CIPHER + 0x4C, 2);
        if self.has(base::CIPHER + 0xB0, 0) {
            self.raise(source::CIPHER, true);
        }
    }

    // Long numbers.

    fn long(&self, at: u32, words: u32) -> BigUint {
        BigUint::from_bytes_le(&self.bytes(at, words * 4))
    }

    fn set_long(&mut self, at: u32, words: u32, value: &BigUint) {
        let mut bytes = value.to_bytes_le();
        bytes.resize(words as usize * 4, 0);
        self.set_bytes(at, &bytes);
    }

    pub(super) fn write_long(&mut self, k: u32, value: u32) {
        const M: u32 = base::LONG;
        const Z: u32 = base::LONG + 0x200;
        const Y: u32 = base::LONG + 0x400;
        const X: u32 = base::LONG + 0x600;
        let words = (self.get(base::LONG + 0x804) & 0x7F) + 1;
        match k {
            0x80C | 0x810 | 0x814 if value & 1 != 0 => {
                if k == 0x814 {
                    // One of the two is in the upper half of the place for the result.
                    let half = words / 2;
                    let product = self.long(X, half) * self.long(Z + half * 4, half);
                    self.set_long(Z, words.min(96), &product);
                } else {
                    let (x, y, m) = (self.long(X, words), self.long(Y, words), self.long(M, words));
                    if m != BigUint::ZERO {
                        let z = if k == 0x80C { x.modpow(&y, &m) } else { x * y % &m };
                        self.set_long(Z, words, &z);
                    }
                }
                if self.has(base::LONG + 0x82C, 0) {
                    self.raise(source::LONG, true);
                }
            }
            0x81C => self.raise(source::LONG, false),
            0x808..=0x81C => {}
            _ => self.set(base::LONG + k, value),
        }
    }

    // Curves.

    pub(super) fn write_curve(&mut self, k: u32, value: u32) {
        match k {
            0x0C | 0x10 => {}
            0x14 => {
                self.set(base::CURVE + k, value);
                self.tell_curve();
            }
            0x18 => {
                self.set(base::CURVE + 0x0C, self.get(base::CURVE + 0x0C) & !value);
                self.tell_curve();
            }
            0x1C => {
                let verdict = self.get(base::CURVE + k) & 1 << 8;
                self.set(base::CURVE + k, value & !(3 | 1 << 8) | verdict);
                if value & 1 != 0 {
                    self.curve();
                    self.set(base::CURVE + 0x0C, 1);
                    self.tell_curve();
                }
            }
            _ => self.set(base::CURVE + k, value),
        }
    }

    fn tell_curve(&mut self) {
        let told = self.get(base::CURVE + 0x0C) & self.get(base::CURVE + 0x14) & 1;
        self.set(base::CURVE + 0x10, told);
        self.raise(source::CURVE, told != 0);
    }

    fn curve(&mut self) {
        let conf = self.get(base::CURVE + 0x1C);
        let curve = Curve::new(conf >> 2 & 1 != 0);
        let words = if conf >> 2 & 1 != 0 { 8 } else { 6 };
        let (at_x, at_y) = (base::CURVE + 0x120, base::CURVE + 0x140);
        let factor = self.long(base::CURVE + 0x100, words);
        let point = (self.long(at_x, words), self.long(at_y, words));
        let mode = conf >> 5 & 7;
        let mut is_right = true;
        if mode & 2 != 0 {
            is_right = curve.holds(&point);
            self.set(base::CURVE + 0x1C, conf & !(1 << 8) | u32::from(is_right) << 8);
        }
        if mode & 1 == mode >> 1 & 1 && is_right {
            let (x, y) = curve.times(&factor, &point).unwrap_or_default();
            self.set_long(at_x, words, &x);
            self.set_long(at_y, words, &y);
        }
    }
}

type Point = (BigUint, BigUint);

/// A curve y² = x³ − 3x + b over the numbers up to a prime.
struct Curve {
    prime: BigUint,
    b: BigUint,
}

impl Curve {
    /// Those of 192 and 256 bits that the American standard has.
    fn new(is_long: bool) -> Curve {
        let number = |text: &[u8]| BigUint::parse_bytes(text, 16).unwrap_or_default();
        if is_long {
            Curve {
                prime: number(b"ffffffff00000001000000000000000000000000ffffffffffffffffffffffff"),
                b: number(b"5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b"),
            }
        } else {
            Curve {
                prime: number(b"fffffffffffffffffffffffffffffffeffffffffffffffff"),
                b: number(b"64210519e59c80e70fa7e9ab72243049feb8deecc146b9b1"),
            }
        }
    }

    fn less(&self, a: BigUint, b: &BigUint) -> BigUint {
        (a + &self.prime - b % &self.prime) % &self.prime
    }

    fn holds(&self, (x, y): &Point) -> bool {
        let p = &self.prime;
        let right = self.less(x * x * x + &self.b, &(x * 3u32));
        y * y % p == right && x < p && y < p
    }

    /// The sum of two points. None is the point at infinity.
    fn sum(&self, a: &Point, b: &Point) -> Option<Point> {
        let p = &self.prime;
        let (over, under) = if a.0 == b.0 {
            if a.1 != b.1 || a.1 == BigUint::ZERO {
                return None;
            }
            (self.less(&a.0 * &a.0 * 3u32, &BigUint::from(3u32)), &a.1 * 2u32 % p)
        } else {
            (self.less(b.1.clone(), &a.1), self.less(b.0.clone(), &a.0))
        };
        let slope = over * under.modinv(p)? % p;
        let x = self.less(self.less(&slope * &slope, &a.0), &b.0);
        let y = self.less(slope * self.less(a.0.clone(), &x), &a.1);
        Some((x, y))
    }

    fn times(&self, factor: &BigUint, point: &Point) -> Option<Point> {
        let mut sum: Option<Point> = None;
        for bit in (0..factor.bits()).rev() {
            sum = sum.and_then(|s| self.sum(&s, &s));
            if factor.bit(bit) {
                sum = match sum {
                    Some(s) => self.sum(&s, point),
                    None => Some(point.clone()),
                };
            }
        }
        sum
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Twice the base point of P-256, from the test values of the standard.
    #[test]
    fn a_curve_adds_points() {
        let n = |t: &str| BigUint::parse_bytes(t.as_bytes(), 16).unwrap();
        let base = (
            n("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296"),
            n("4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5"),
        );
        let curve = Curve::new(true);
        assert!(curve.holds(&base));
        let twice = curve.times(&BigUint::from(2u32), &base).unwrap();
        assert_eq!(twice.0, n("7cf27b188d034f7e8a52380304b51ac3c08969e277f21b35a60b48fc47669978"));
        assert!(curve.holds(&twice));
        let order = n("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551");
        assert!(curve.times(&order, &base).is_none());
    }
}
