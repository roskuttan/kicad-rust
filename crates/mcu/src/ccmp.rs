//! How WPA2 protects each frame of Wi-Fi: CCMP, with AES in counter mode and a sum over everything.

use aes::Aes128;
use aes::cipher::{BlockEncrypt, KeyInit, generic_array::GenericArray};

pub type Block = [u8; 16];

fn cipher(key: &Block) -> Aes128 {
    Aes128::new(GenericArray::from_slice(key))
}

fn turn(cipher: &Aes128, block: Block) -> Block {
    let mut b = GenericArray::from(block);
    cipher.encrypt_block(&mut b);
    b.into()
}

/// Bytes of a frame before what it carries.
pub fn head_of(frame: &[u8]) -> usize {
    let has_quality = frame[0] & 0x8C == 0x88;
    24 + if frame[1] & 3 == 3 { 6 } else { 0 } + if has_quality { 2 } else { 0 }
}

/// What goes into the sum and the stream of a protected frame (CCMP), from its beginning.
struct Shape {
    head: usize,
    nonce: [u8; 13],
    known: Vec<u8>,
}

fn shape(frame: &[u8], number: u64) -> Shape {
    let head = head_of(frame);
    let has_quality = frame[0] & 0x8C == 0x88;
    let is_order = frame[0] & 0x0C == 0;
    let class = if has_quality { frame[head - 2] & 15 } else { 0 };
    let mut nonce = [0; 13];
    nonce[0] = class | u8::from(is_order) << 4;
    nonce[1..7].copy_from_slice(&frame[10..16]);
    nonce[7..].copy_from_slice(&number.to_be_bytes()[2..]);
    // What may change on the way doesn't count.
    let first = if is_order { frame[0] } else { frame[0] & 0x8F };
    let second = frame[1] & if has_quality { 0x47 } else { 0xC7 } | 0x40;
    let mut known = vec![first, second];
    known.extend(&frame[4..22]);
    known.extend([frame[22] & 15, 0]);
    known.extend(&frame[24..head.min(30).max(24)][..if frame[1] & 3 == 3 { 6 } else { 0 }]);
    if has_quality {
        known.extend([class, 0]);
    }
    Shape { head, nonce, known }
}

/// The sum over a frame with 8 bytes, and the bytes turned by the stream.
fn guard(key: &Block, shape: &Shape, data: &[u8], is_hidden: bool) -> (Vec<u8>, [u8; 8]) {
    let cipher = cipher(key);
    let start = |first: u8, last: u16| {
        let mut block = [0; 16];
        block[0] = first;
        block[1..14].copy_from_slice(&shape.nonce);
        block[14..].copy_from_slice(&last.to_be_bytes());
        block
    };
    let mut turned = data.to_vec();
    for (piece, k) in turned.chunks_mut(16).zip(1u16..) {
        let stream = turn(&cipher, start(1, k));
        piece.iter_mut().zip(stream).for_each(|(p, s)| *p ^= s);
    }
    let plain: &[u8] = if is_hidden { &turned } else { data };
    let mut sum = turn(&cipher, start(0x59, data.len() as u16));
    let mut add = |bytes: &[u8]| {
        for piece in bytes.chunks(16) {
            sum.iter_mut().zip(piece).for_each(|(s, p)| *s ^= p);
            sum = turn(&cipher, sum);
        }
    };
    let mut known = (shape.known.len() as u16).to_be_bytes().to_vec();
    known.extend(&shape.known);
    add(&known);
    add(plain);
    let stream = turn(&cipher, start(1, 0));
    let sum = std::array::from_fn(|k| sum[k] ^ stream[k]);
    (turned, sum)
}

/// Protects a frame: gives it with 8 bytes behind its beginning and 8 at its end.
pub fn protect(key: &Block, frame: &[u8], number: u64, slot: u8) -> Vec<u8> {
    let shape = shape(frame, number);
    let (hidden, sum) = guard(key, &shape, &frame[shape.head..], false);
    let n = number.to_le_bytes();
    let mut out = frame[..shape.head].to_vec();
    out[1] |= 0x40;
    out.extend([n[0], n[1], 0, 0x20 | slot << 6, n[2], n[3], n[4], n[5]]);
    out.extend(hidden);
    out.extend(sum);
    out
}

/// The number of a protected frame.
pub fn number_of(frame: &[u8]) -> Option<u64> {
    let n = frame.get(head_of(frame)..)?.get(..8)?;
    Some(u64::from_le_bytes([n[0], n[1], n[4], n[5], n[6], n[7], 0, 0]))
}

/// The frame without its protection. None if its key is another one, or something was changed.
pub fn open(key: &Block, frame: &[u8]) -> Option<Vec<u8>> {
    let shape = shape(frame, number_of(frame)?);
    let body = frame.get(shape.head + 8..)?;
    let (data, sum) = body.split_at_checked(body.len().checked_sub(8)?)?;
    let (plain, right) = guard(key, &shape, data, true);
    (sum == right).then(|| {
        let mut out = frame[..shape.head].to_vec();
        out[1] &= !0x40;
        out.extend(plain);
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(text: &str) -> Vec<u8> {
        let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
        let byte = |p: &[u8]| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap();
        digits.chunks(2).map(byte).collect()
    }

    /// The example of IEEE 802.11 for CCMP (J.6.4).
    #[test]
    fn a_frame_is_protected_as_published() {
        let key: Block = bytes("c97c1f67ce371185514a8a19f2bdd52f").try_into().unwrap();
        let head = "0848c32c0fd2e128a57c5030f1844408abaea5b8fcba8033";
        let data = "f8ba1a55d02f85ae967bb62fb6cda8eb7e78a050";
        let plain = bytes(&format!("{head}{data}"));
        let out = protect(&key, &plain, 0xB5039776E70C, 0);
        let right = format!(
            "{head}0ce70020769703b5f3d0a2fe9a3dbf2342a643e43246e80c3c04d01978 45ce0b16f97623"
        );
        assert_eq!(out, bytes(&right));
        let mut open_again = plain.clone();
        open_again[1] &= !0x40;
        assert_eq!(open(&key, &out), Some(open_again));
        assert_eq!(open(&[0; 16], &out), None);
    }
}
