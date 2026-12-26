//! The keys of WPA2: from the password to the keys of one connection, and how they protect frames.

use aes::Aes128;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use sha1::{Digest, Sha1};

pub use ecad_mcu::ccmp::{Block, head_of, number_of, open, protect};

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
    let mut parts: Vec<[u8; 8]> =
        data[8..].chunks_exact(8).map(|c| c.try_into().unwrap()).collect();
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
}
