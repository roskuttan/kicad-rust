//! A phone that joins a network which a board opens itself. So its web page can be opened without another
//! radio, as that of a board that wants to be told a network and a password.

use crate::frames::*;
use crate::keys::{self, Block, Pair};
use ecad_mcu::Frame;
use std::net::Ipv4Addr;

/// A network that a board opens.
#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    pub mac: Mac,
    pub name: Vec<u8>,
    pub is_guarded: bool,
    /// It only lets in who can do WPA3.
    pub is_new: bool,
    pub megahertz: u16,
    heard: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Proves,
    Joins,
    /// It waits for the messages about keys, or answers them.
    Keys,
    /// It wants an address.
    Asks,
    Joined,
    /// No password that is known was right.
    Wrong,
}

/// The way into one network.
#[derive(Clone, Debug)]
struct Link {
    to: Mac,
    step: Step,
    /// When it did this step last, and how often.
    since: f64,
    times: u32,
    passwords: Vec<String>,
    password: usize,
    nonce: [u8; 32],
    keys: Option<Pair>,
    group: Option<Block>,
    number: u64,
    heard: [u64; 2],
    count: u64,
    address: Option<Ipv4Addr>,
    /// The address of the board.
    board: Ipv4Addr,
}

pub struct Phone {
    /// The networks that boards open.
    pub open: Vec<Open>,
    link: Option<Link>,
    out: Vec<Frame>,
    order: u16,
    free: f64,
    chance: u64,
}

pub const PHONE: Mac = [0x02, 0xEC, 0xAD, 0, 2, 0];
/// Seconds after which a network that says nothing is gone.
const GONE: f64 = 3.0;
/// Seconds until it tries a step again.
const PATIENCE: f64 = 0.5;
const THINKS: f64 = 300e-6;
/// The usual address of a board in its own network.
const BOARD: Ipv4Addr = Ipv4Addr::new(192, 168, 4, 1);
/// The address that it takes if nobody gives it one.
const USUAL: Ipv4Addr = Ipv4Addr::new(192, 168, 4, 2);

impl Default for Phone {
    fn default() -> Phone {
        let (open, out) = (Vec::new(), Vec::new());
        Phone { open, link: None, out, order: 0, free: 0.0, chance: 0x9E37_79B9_7F4A_7C15 }
    }
}

impl Phone {
    /// How far it is with the network that it was told to join.
    pub fn step(&self) -> Option<(Mac, Step)> {
        self.link.as_ref().map(|l| (l.to, l.step))
    }

    /// The addresses of the board and of the phone in that network.
    pub fn addresses(&self) -> Option<[Ipv4Addr; 2]> {
        let link = self.link.as_ref().filter(|l| l.step == Step::Joined)?;
        Some([link.board, link.address?])
    }

    /// Joins the network of a board, or leaves all with None. One password after the other is tried.
    pub fn join(&mut self, to: Option<Mac>, passwords: Vec<String>, now: f64) {
        if let Some(old) = self.link.take() {
            let mut out = begin(LEAVE, old.to, PHONE, old.to);
            out.extend([3, 0]);
            self.send(out, now);
        }
        let Some(to) = to else { return };
        self.link = Some(Link {
            to,
            step: Step::Proves,
            since: f64::NEG_INFINITY,
            times: 0,
            passwords,
            password: 0,
            nonce: [0; 32],
            keys: None,
            group: None,
            number: 0,
            heard: [0; 2],
            count: 0,
            address: None,
            board: BOARD,
        });
    }

    fn send(&mut self, mut bytes: Vec<u8>, at: f64) {
        self.order = self.order.wrapping_add(16);
        bytes[22..24].copy_from_slice(&self.order.to_le_bytes());
        let to = mac(&bytes[4..]);
        let megahertz = self.open.iter().find(|o| o.mac == to).map_or(2437, |o| o.megahertz);
        let rate = if bytes[0] & 0x0C == 8 { 54.0 } else { 1.0 };
        let mut frame = Frame { bytes: bytes.into(), megahertz, dbm: -40, rate, at };
        frame.at = at.max(self.free) + frame.seconds();
        self.free = frame.at;
        self.out.push(frame);
    }

    /// Does what is due, and gives the frames that are on their way.
    pub fn go_on(&mut self, now: f64) -> Vec<Frame> {
        self.open.retain(|o| now - o.heard < GONE);
        let is_there = |l: &Link| self.open.iter().any(|o| o.mac == l.to);
        if let Some(link) = self.link.as_ref().filter(|l| is_there(l)) {
            let is_done = matches!(link.step, Step::Joined | Step::Wrong);
            if !is_done && now - link.since > PATIENCE {
                self.try_again(now);
            }
        } else if let Some(link) = &mut self.link {
            // It comes back with the network.
            (link.step, link.since, link.times) = (Step::Proves, now, 0);
        }
        std::mem::take(&mut self.out)
    }

    fn try_again(&mut self, now: f64) {
        let Some(link) = &mut self.link else { return };
        link.times += 1;
        if link.times > 8 && link.step != Step::Asks {
            self.fail(now);
            return;
        }
        if link.times > 5 && link.step == Step::Asks {
            (link.address, link.step) = (Some(USUAL), Step::Joined);
            return;
        }
        if link.step == Step::Keys {
            // The other one asks again by itself.
            link.since = now;
            return;
        }
        self.act(now);
    }

    /// Another password, or none is left.
    fn fail(&mut self, now: f64) {
        let Some(link) = &mut self.link else { return };
        link.password += 1;
        link.times = 0;
        link.since = now;
        link.step = Step::Proves;
        if link.password >= link.passwords.len() {
            link.password = 0;
            link.step = Step::Wrong;
        }
    }

    /// Goes to a step and does it.
    fn go(&mut self, step: Step, now: f64) {
        if let Some(link) = &mut self.link {
            (link.step, link.times) = (step, 0);
        }
        self.act(now);
    }

    fn act(&mut self, now: f64) {
        let Some(link) = &mut self.link else { return };
        link.since = now;
        let (to, step) = (link.to, link.step);
        let Some(open) = self.open.iter().find(|o| o.mac == to) else { return };
        match step {
            Step::Proves => {
                let mut out = begin(PROVE, to, PHONE, to);
                out.extend([0, 0, 1, 0, 0, 0]);
                self.send(out, now);
            }
            Step::Joins => {
                let mut out = begin(JOIN, to, PHONE, to);
                out.extend([1 | u8::from(open.is_guarded) << 4, 4, 3, 0]);
                field(&mut out, 0, &open.name);
                field(&mut out, 1, &SLOW_RATES);
                field(&mut out, 50, &FAST_RATES);
                if open.is_guarded {
                    out.extend(GUARDED);
                }
                self.send(out, now);
            }
            Step::Asks => {
                let wanted = link.address;
                self.give(&crate::net::ask_address(PHONE, wanted), now);
            }
            _ => {}
        }
    }

    /// Sends an Ethernet frame to the board.
    pub fn give(&mut self, ethernet: &[u8], at: f64) {
        let Some(link) = &mut self.link else { return };
        if !matches!(link.step, Step::Asks | Step::Joined) {
            return;
        }
        let frame = wrap_data_up(ethernet, link.to);
        link.number += 1;
        let frame = match &link.keys {
            Some(k) => keys::protect(&k.guards, &frame, link.number, 0),
            None => frame,
        };
        self.send(frame, at);
    }

    /// Hears a frame. Gives the Ethernet frame in it, if there is one that is for it.
    pub fn hear(&mut self, frame: &Frame) -> Option<Vec<u8>> {
        let b = &frame.bytes;
        if b.len() < 24 {
            return None;
        }
        let from = mac(&b[10..]);
        if b[0] == BEACON {
            self.see(b, from, frame);
            return None;
        }
        let to = mac(&b[4..]);
        let link = self.link.as_mut().filter(|l| l.to == from)?;
        if to != PHONE && to[0] & 1 == 0 {
            return None;
        }
        let at = frame.at + THINKS;
        let status = |k: usize| b.get(k..k + 2) == Some(&[0, 0]);
        match (b[0], link.step) {
            (PROVE, Step::Proves) if status(28) => self.go(Step::Joins, at),
            (JOINED, Step::Joins) if status(26) => {
                let is_guarded = self.open.iter().any(|o| o.mac == from && o.is_guarded);
                link.keys = None;
                (link.number, link.heard) = (0, [0; 2]);
                self.go(if is_guarded { Step::Keys } else { Step::Asks }, at);
            }
            (LEAVE | DROP, step) if step != Step::Wrong => {
                // Thrown out while it proved that it knows the password: it was a wrong one.
                if step == Step::Keys {
                    self.fail(at);
                } else {
                    (link.step, link.since) = (Step::Proves, at);
                }
            }
            (kind, _) if kind & 0x4C == 8 => return self.data(b, at),
            _ => {}
        }
        None
    }

    fn see(&mut self, b: &[u8], from: Mac, frame: &Frame) {
        let fields = b.get(36..).unwrap_or(&[]);
        let guard = find(fields, 48);
        // The ways to prove that one knows the password: 2 is that of WPA2.
        let ways = guard.and_then(|g| {
            let several = usize::from(*g.get(6)?);
            let count = usize::from(*g.get(8 + 4 * several)?);
            g.get(10 + 4 * several..)?.get(..4 * count)
        });
        let is_new = ways.is_some_and(|w| !w.chunks(4).any(|w| w[3] == 2 || w[3] == 6));
        let new = Open {
            mac: from,
            name: find(fields, 0).unwrap_or(&[]).to_vec(),
            is_guarded: guard.is_some(),
            is_new,
            megahertz: frame.megahertz,
            heard: frame.at,
        };
        match self.open.iter_mut().find(|o| o.mac == from) {
            Some(own) => *own = new,
            None => self.open.push(new),
        }
    }

    fn data(&mut self, b: &[u8], at: f64) -> Option<Vec<u8>> {
        let link = self.link.as_mut()?;
        let plain = if b[1] & 0x40 != 0 {
            let is_group = b[4] & 1 != 0;
            let number = keys::number_of(b)?;
            let heard = &mut link.heard[usize::from(is_group)];
            if number <= *heard {
                return None;
            }
            let key = if is_group { link.group? } else { link.keys?.guards };
            let plain = keys::open(&key, b)?;
            *heard = number;
            plain
        } else {
            b.to_vec()
        };
        let ethernet = unwrap_data(&plain)?;
        // The network says again what it said to all.
        if mac(&ethernet[6..]) == PHONE {
            return None;
        }
        if ethernet[12..14] == KEYS.to_be_bytes() {
            self.hear_keys(&ethernet[14..], at);
            return None;
        }
        match link.step {
            Step::Asks => {
                let (kind, own, board) = crate::net::given_address(&ethernet)?;
                link.address = Some(own);
                link.board = board;
                match kind {
                    2 => self.act(at),
                    5 => link.step = Step::Joined,
                    _ => link.address = None,
                }
                None
            }
            Step::Joined => Some(ethernet),
            _ => None,
        }
    }

    fn hear_keys(&mut self, bytes: &[u8], at: f64) {
        let Some(message) = KeyMessage::read(bytes) else { return };
        let nonce: [u8; 32] = std::array::from_fn(|_| {
            self.chance ^= self.chance << 13;
            self.chance ^= self.chance >> 7;
            self.chance ^= self.chance << 17;
            (self.chance >> 32) as u8
        });
        let Some(link) = &mut self.link else { return };
        let Some(open) = self.open.iter().find(|o| o.mac == link.to) else { return };
        let is_pair = message.info & KeyMessage::PAIR != 0;
        let has_proof = message.info & KeyMessage::PROOF != 0;
        let answer = |info: u16, nonce: [u8; 32], data: Vec<u8>, pair: &Pair| {
            let info = info | KeyMessage::PROOF;
            let message = KeyMessage { info, count: message.count, nonce, proof: [0; 16], data };
            let bytes = message.write(Some(&pair.proves));
            [&link.to[..], &PHONE, &KEYS.to_be_bytes(), &bytes].concat()
        };
        if is_pair && !has_proof {
            let Some(password) = link.passwords.get(link.password) else { return self.fail(at) };
            let key = keys::master(password, &open.name);
            let pair = keys::pair(&key, [&link.to, &PHONE], [&message.nonce, &nonce]);
            let out = answer(KeyMessage::PAIR, nonce, GUARDED.to_vec(), &pair);
            (link.nonce, link.keys) = (nonce, Some(pair));
            let out = wrap_data_up(&out, link.to);
            self.send(out, at);
            return;
        }
        let Some(pair) = link.keys.filter(|k| KeyMessage::is_by(bytes, &k.proves)) else { return };
        if let Some(data) = keys::unwrap(&pair.hides, &message.data) {
            // Fields that begin with 221, a length, and a number for what they are: 1 is the key for all.
            let mut rest = &data[..];
            while let [0xDD, len, others @ ..] | [_, len, others @ ..] = rest {
                let Some((this, others)) = others.split_at_checked(usize::from(*len)) else {
                    break;
                };
                if this.starts_with(&[0, 0x0F, 0xAC, 1]) && this.len() >= 22 {
                    link.group = this[6..22].try_into().ok();
                }
                rest = others;
            }
        }
        let info = if is_pair { KeyMessage::PAIR } else { 0 } | KeyMessage::SAFE;
        let out = answer(info, [0; 32], Vec::new(), &pair);
        link.count = message.count;
        if link.step == Step::Keys {
            let out = wrap_data_up(&out, link.to);
            self.send(out, at);
            self.go(Step::Asks, at + 1e-3);
        } else {
            self.give(&out, at);
        }
    }
}
