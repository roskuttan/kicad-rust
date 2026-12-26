//! The keys of WPA2: from the password to the keys of one connection, and how they protect frames.

use aes::Aes128;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use sha1::{Digest, Sha1};

type Block = [u8; 16];

/// HMAC with SHA-1 over several pieces.
pub fn hmac(key: &[u8], pieces: &[&[u8]]) -> [u8; 20] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..20].copy_from_slice(&Sha1::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha1::new();
    inner.update(block.map(|b| b ^ 0x36));
    pieces.iter().for_each(|p| inner.update(p));
    let mut outer = Sha1::new();
    outer.update(block.map(|b| b ^ 0x5C));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// The key that a password and the name of a network give (PBKDF2, 4,096 rounds).
pub fn master(password: &str, network: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    for (part, number) in out.chunks_mut(20).zip(1u32..) {
        let mut round = hmac(password.as_bytes(), &[network, &number.to_be_bytes()]);
        let mut sum = round;
        for _ in 1..4096 {
            round = hmac(password.as_bytes(), &[&round]);
            sum.iter_mut().zip(round).for_each(|(s, r)| *s ^= r);
        }
        part.copy_from_slice(&sum[..part.len()]);
    }
    out
}

/// The keys of one connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    /// Proves who wrote the messages about keys.
    pub proves: Block,
    /// Hides the keys in them.
    pub hides: Block,
    /// Protects everything afterwards.
    pub guards: Block,
}

/// From the master key, the addresses of both and the random numbers of both.
pub fn pair(master: &[u8; 32], macs: [&[u8; 6]; 2], nonces: [&[u8; 32]; 2]) -> Pair {
    let mut data = Vec::with_capacity(76);
    data.extend(macs[0].min(macs[1]));
    data.extend(macs[0].max(macs[1]));
    data.extend(nonces[0].min(nonces[1]));
    data.extend(nonces[0].max(nonces[1]));
    let mut out = Vec::with_capacity(60);
    for k in 0..3u8 {
        out.extend(hmac(master, &[b"Pairwise key expansion\0", &data, &[k]]));
    }
    let part = |k: usize| out[k * 16..][..16].try_into().unwrap();
    Pair { proves: part(0), hides: part(1), guards: part(2) }
}

fn cipher(key: &Block) -> Aes128 {
    Aes128::new(GenericArray::from_slice(key))
}

fn turn(cipher: &Aes128, block: Block) -> Block {
    let mut b = GenericArray::from(block);
    cipher.encrypt_block(&mut b);
    b.into()
}

/// Hides a key in another one (RFC 3394). The length has to be a multiple of 8.
pub fn wrap(key: &Block, data: &[u8]) -> Vec<u8> {
    let cipher = cipher(key);
    let mut sum = [0xA6u8; 8];
    let mut parts: Vec<[u8; 8]> = data.chunks_exact(8).map(|c| c.try_into().unwrap()).collect();
    let count = parts.len() as u64;
    for round in 0..6 {
        for (k, part) in (1u64..).zip(&mut parts) {
            let mut block = [0; 16];
            block[..8].copy_from_slice(&sum);
            block[8..].copy_from_slice(part);
            let block = turn(&cipher, block);
            sum.copy_from_slice(&block[..8]);
            let step = (round * count + k).to_be_bytes();
            sum.iter_mut().zip(step).for_each(|(s, t)| *s ^= t);
            part.copy_from_slice(&block[8..]);
        }
    }
    sum.into_iter().chain(parts.into_iter().flatten()).collect()
}

/// Finds a hidden key again. None if it was hidden with another one.
pub fn unwrap(key: &Block, data: &[u8]) -> Option<Vec<u8>> {
    let cipher = cipher(key);
    let mut sum: [u8; 8] = data.get(..8)?.try_into().ok()?;
    let mut parts: Vec<[u8; 8]> = data[8..].chunks_exact(8).map(|c| c.try_into().unwrap()).collect();
    let count = parts.len();
    for round in (0..6).rev() {
        for (k, part) in parts.iter_mut().enumerate().rev() {
            let step = ((round * count + k + 1) as u64).to_be_bytes();
            let mut block = [0; 16];
            (0..8).for_each(|b| block[b] = sum[b] ^ step[b]);
            block[8..].copy_from_slice(part);
            let mut block = GenericArray::from(block);
            cipher.decrypt_block(&mut block);
            sum.copy_from_slice(&block[..8]);
            part.copy_from_slice(&block[8..]);
        }
    }
    (sum == [0xA6; 8]).then(|| parts.into_iter().flatten().collect())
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

    /// The examples of IEEE 802.11 (J.4.2) and of RFC 3394 (4.1).
    #[test]
    fn keys_are_as_published() {
        let key = master("password", b"IEEE");
        let right = "f42c6fc52df0ebef9ebb4b90b38a5f902e83fe1b135a70e23aed762e9710a12e";
        assert_eq!(key.to_vec(), bytes(right));
        let key: Block = bytes("000102030405060708090A0B0C0D0E0F").try_into().unwrap();
        let data = bytes("00112233445566778899AABBCCDDEEFF");
        let hidden = wrap(&key, &data);
        let right = "1FA68B0A8112B447AEF34BD8FB5A7B829D3E862371D2CFE5";
        assert_eq!(hidden, bytes(right));
        assert_eq!(unwrap(&key, &hidden), Some(data));
        assert_eq!(unwrap(&[1; 16], &hidden), None);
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
