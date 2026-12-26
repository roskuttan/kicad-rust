//! Wi-Fi frames, as IEEE 802.11 writes them: what a router says and what it reads of others.

pub type Mac = [u8; 6];
pub const ALL: Mac = [0xFF; 6];

/// Kinds of frames: the first byte.
pub const JOIN: u8 = 0x00;
pub const JOINED: u8 = 0x10;
pub const JOIN_AGAIN: u8 = 0x20;
pub const JOINED_AGAIN: u8 = 0x30;
pub const ASK: u8 = 0x40;
pub const ANSWER: u8 = 0x50;
pub const BEACON: u8 = 0x80;
pub const LEAVE: u8 = 0xA0;
pub const PROVE: u8 = 0xB0;
pub const DROP: u8 = 0xC0;
pub const WAKE: u8 = 0xA4;

/// The kind of what an Ethernet frame carries, for messages about keys.
pub const KEYS: u16 = 0x888E;

/// WPA2 with a password: AES for everybody and for one.
pub const GUARDED: [u8; 22] = [
    0x30, 20, 1, 0, 0, 0x0F, 0xAC, 4, 1, 0, 0, 0x0F, 0xAC, 4, 1, 0, 0, 0x0F, 0xAC, 2, 0, 0,
];

pub fn mac(bytes: &[u8]) -> Mac {
    std::array::from_fn(|k| bytes.get(k).copied().unwrap_or(0))
}

/// The beginning of a frame that isn't data.
pub fn begin(kind: u8, to: Mac, from: Mac, network: Mac) -> Vec<u8> {
    let mut out = vec![kind, 0, 0, 0];
    [to, from, network].iter().for_each(|m| out.extend(m));
    out.extend([0, 0]);
    out
}

/// Adds a field with its number and length.
pub fn field(out: &mut Vec<u8>, number: u8, bytes: &[u8]) {
    out.extend([number, bytes.len() as u8]);
    out.extend(bytes);
}

/// The contents of a field, from where the fields begin.
pub fn find(mut fields: &[u8], number: u8) -> Option<&[u8]> {
    while let [n, len, rest @ ..] = fields {
        let (this, others) = rest.split_at_checked(usize::from(*len))?;
        if *n == number {
            return Some(this);
        }
        fields = others;
    }
    None
}

pub fn channel_of(megahertz: u16) -> u8 {
    match megahertz {
        2484 => 14,
        m => (m.saturating_sub(2407) / 5) as u8,
    }
}

/// What a network tells about itself.
pub struct Notice<'a> {
    pub name: &'a [u8],
    pub megahertz: u16,
    pub is_guarded: bool,
    /// The numbers of those who sleep and have something to fetch. None in an answer.
    pub waiting: Option<Vec<u16>>,
    /// The clock of the network, in microseconds.
    pub micros: u64,
    /// The next group frames may come now. It counts down to 0.
    pub until_group: u8,
}

/// 102,400 µs.
pub const INTERVAL: u16 = 100;

impl Notice<'_> {
    pub fn abilities(&self) -> [u8; 2] {
        [1 | u8::from(self.is_guarded) << 4, 4]
    }

    pub fn write(&self, out: &mut Vec<u8>) {
        out.extend(self.micros.to_le_bytes());
        out.extend(INTERVAL.to_le_bytes());
        out.extend(self.abilities());
        field(out, 0, self.name);
        field(out, 1, &SLOW_RATES);
        field(out, 3, &[channel_of(self.megahertz)]);
        if let Some(waiting) = &self.waiting {
            let mut map = vec![0u8; 1 + waiting.iter().max().map_or(0, |m| usize::from(m / 8))];
            waiting.iter().for_each(|m| map[usize::from(m / 8)] |= 1 << (m % 8));
            // Number 0 stands for frames to all.
            let to_all = map[0] & 1;
            map[0] &= !1;
            let mut all = vec![self.until_group, 1, to_all];
            all.extend(map);
            field(out, 5, &all);
        }
        field(out, 42, &[0]);
        if self.is_guarded {
            out.extend(GUARDED);
        }
        field(out, 50, &FAST_RATES);
    }
}

/// 1, 2, 5.5 and 11, which everybody has to know, then 6, 9, 12, 18 Mbit/s.
pub const SLOW_RATES: [u8; 8] = [0x82, 0x84, 0x8B, 0x96, 12, 18, 24, 36];
pub const FAST_RATES: [u8; 4] = [48, 72, 96, 108];

/// An Ethernet frame in one of a network, from the router to somebody.
pub fn wrap_data(ethernet: &[u8], network: Mac) -> Vec<u8> {
    let mut out = begin(0x08, mac(ethernet), network, mac(&ethernet[6..]));
    out[1] = 2;
    out.extend([0xAA, 0xAA, 3, 0, 0, 0]);
    out.extend(&ethernet[12..]);
    out
}

/// An Ethernet frame in one of a network, from somebody who joined to the router.
pub fn wrap_data_up(ethernet: &[u8], network: Mac) -> Vec<u8> {
    let mut out = begin(0x08, network, mac(&ethernet[6..]), mac(ethernet));
    out[1] = 1;
    out.extend([0xAA, 0xAA, 3, 0, 0, 0]);
    out.extend(&ethernet[12..]);
    out
}

/// The Ethernet frame in a frame with data that isn't protected.
pub fn unwrap_data(frame: &[u8]) -> Option<Vec<u8>> {
    let body = frame.get(crate::keys::head_of(frame)..)?;
    let rest = body.strip_prefix(&[0xAA, 0xAA, 3, 0, 0, 0])?;
    let (to, from) = match frame[1] & 3 {
        1 => (&frame[16..22], &frame[10..16]),
        2 => (&frame[4..10], &frame[16..22]),
        _ => (&frame[4..10], &frame[10..16]),
    };
    Some([to, from, rest].concat())
}

/// A message about keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyMessage {
    pub info: u16,
    pub count: u64,
    pub nonce: [u8; 32],
    pub proof: [u8; 16],
    pub data: Vec<u8>,
}

impl KeyMessage {
    pub const PAIR: u16 = 1 << 3;
    pub const INSTALL: u16 = 1 << 6;
    pub const ACK: u16 = 1 << 7;
    pub const PROOF: u16 = 1 << 8;
    pub const SAFE: u16 = 1 << 9;
    pub const HIDDEN: u16 = 1 << 12;

    pub fn read(bytes: &[u8]) -> Option<KeyMessage> {
        if bytes.len() < 99 || bytes[1] != 3 || bytes[4] != 2 {
            return None;
        }
        let len = u16::from_be_bytes([bytes[97], bytes[98]]);
        Some(KeyMessage {
            info: u16::from_be_bytes([bytes[5], bytes[6]]),
            count: u64::from_be_bytes(bytes[9..17].try_into().ok()?),
            nonce: bytes[17..49].try_into().ok()?,
            proof: bytes[81..97].try_into().ok()?,
            data: bytes.get(99..99 + usize::from(len))?.to_vec(),
        })
    }

    /// The bytes, with a proof if the message says that it has one.
    pub fn write(&self, proves: Option<&[u8; 16]>) -> Vec<u8> {
        let mut out = vec![2, 3];
        out.extend((95 + self.data.len() as u16).to_be_bytes());
        // It is about AES, with proofs by SHA-1.
        out.push(2);
        out.extend((self.info | 2).to_be_bytes());
        out.extend(if self.info & Self::PAIR != 0 { [0, 16] } else { [0, 0] });
        out.extend(self.count.to_be_bytes());
        out.extend(self.nonce);
        out.extend([0; 48]);
        out.extend((self.data.len() as u16).to_be_bytes());
        out.extend(&self.data);
        if let Some(key) = proves {
            let proof = crate::keys::hmac(key, &[&out]);
            out[81..97].copy_from_slice(&proof[..16]);
        }
        out
    }

    /// Whether it was written by someone who knows the key.
    pub fn is_by(bytes: &[u8], key: &[u8; 16]) -> bool {
        let mut plain = bytes.to_vec();
        plain[81..97].fill(0);
        let len = usize::from(u16::from_be_bytes([bytes[2], bytes[3]])) + 4;
        let proof = crate::keys::hmac(key, &[&plain[..len.min(bytes.len())]]);
        proof[..16] == bytes[81..97]
    }
}
