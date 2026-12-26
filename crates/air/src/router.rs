//! A Wi-Fi router. Every program finds the network that it looks for, as the router takes its name.

use crate::frames::*;
use crate::keys::{self, Pair};
use ecad_mcu::Frame;
use std::collections::VecDeque;

/// What a person can choose.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// The name of its network. Without one it takes the name that a program looks for.
    pub name: Option<String>,
    /// Its password. Without one it takes what the program has beside the name.
    pub password: Option<String>,
    /// Whether programs may reach the internet through this computer.
    pub has_internet: bool,
}

/// A network that is there.
#[derive(Clone, Debug)]
pub struct Network {
    pub name: Vec<u8>,
    /// Passwords that may be the right one. A network without any is open.
    pub passwords: Vec<String>,
    pub mac: Mac,
    pub megahertz: u16,
    /// The key for frames to all.
    group: [u8; 16],
    number: u64,
}

/// Someone who joins or has joined.
#[derive(Clone, Debug)]
pub struct Guest {
    pub mac: Mac,
    pub network: usize,
    pub is_joined: bool,
    /// None if there was a password and none that we know was right.
    pub is_wrong: bool,
    has_asked: bool,
    keys: Option<Pair>,
    nonce: [u8; 32],
    count: u64,
    /// The last message about keys, when it went out and how often.
    said: Option<(f64, u32, KeyMessage)>,
    number: u64,
    heard: u64,
    sleeps: bool,
    waiting: VecDeque<Vec<u8>>,
}

pub struct Router {
    settings: Settings,
    pub networks: Vec<Network>,
    pub guests: Vec<Guest>,
    out: Vec<Frame>,
    /// When the next notice of each network is due.
    next: f64,
    beats: u64,
    order: u16,
    /// When the air is free again.
    free: f64,
    chance: u64,
}

/// The network that is there without anybody looking for one.
const OWN_NAME: &str = "Simulated Wi-Fi";
/// Seconds between two notices.
const BEAT: f64 = INTERVAL as f64 * 1024e-6;
/// Seconds until a router has thought.
const THINKS: f64 = 300e-6;

impl Router {
    pub fn new(settings: Settings) -> Router {
        let mut router = Router {
            settings,
            networks: Vec::new(),
            guests: Vec::new(),
            out: Vec::new(),
            next: 0.0,
            beats: 0,
            order: 0,
            free: 0.0,
            chance: 0x2545_F491_4F6C_DD1D,
        };
        let name = router.settings.name.clone().unwrap_or_else(|| OWN_NAME.to_owned());
        let password = router.settings.password.clone();
        router.add(name.as_bytes(), password.into_iter().collect());
        router
    }

    fn add(&mut self, name: &[u8], passwords: Vec<String>) {
        let mut mac = [0x02, 0xEC, 0xAD, 0, 0, 0];
        mac[5] = self.networks.len() as u8 + 1;
        // The channels that don't disturb each other.
        let megahertz = [2437, 2412, 2462][self.networks.len() % 3];
        let group = self.random();
        self.networks.push(Network {
            name: name.to_vec(),
            passwords,
            mac,
            megahertz,
            group,
            number: 0,
        });
    }

    fn random<const N: usize>(&mut self) -> [u8; N] {
        std::array::from_fn(|_| {
            self.chance ^= self.chance << 13;
            self.chance ^= self.chance >> 7;
            self.chance ^= self.chance << 17;
            (self.chance >> 32) as u8
        })
    }

    /// Takes other settings. With another name or password the networks begin anew.
    pub fn set(&mut self, settings: Settings) {
        let is_same = settings.name == self.settings.name && settings.password == self.settings.password;
        self.settings.has_internet = settings.has_internet;
        if !is_same {
            let Router { beats, next, free, chance, .. } = *self;
            *self = Router { beats, next, free, ..Router::new(settings) };
            self.chance ^= chance << 1;
        }
    }

    /// The addresses at which it hears.
    pub fn macs(&self) -> impl Iterator<Item = Mac> {
        self.networks.iter().map(|n| n.mac)
    }

    fn send(&mut self, mut bytes: Vec<u8>, network: usize, at: f64) {
        self.order = self.order.wrapping_add(16);
        bytes[22..24].copy_from_slice(&self.order.to_le_bytes());
        // Data goes quickly, everything else so that everybody understands it.
        let is_quick = bytes[0] & 0x0C == 8 && bytes[4] & 1 == 0;
        let rate = if is_quick { 54.0 } else { 1.0 };
        let megahertz = self.networks[network].megahertz;
        let mut frame = Frame { bytes: bytes.into(), megahertz, dbm: -45, rate, at };
        // One after the other.
        frame.at = at.max(self.free) + frame.seconds();
        self.free = frame.at;
        self.out.push(frame);
    }

    /// Sends what is due up to a moment, and gives everything that is on its way.
    pub fn go_on(&mut self, now: f64) -> Vec<Frame> {
        // Those from before it was there are left out.
        let first = (now / BEAT) as u64;
        if self.beats < first {
            self.beats = first;
            self.next = first as f64 * BEAT;
        }
        while self.next <= now {
            for n in 0..self.networks.len() {
                self.tell(n, self.next.max(now - BEAT));
            }
            self.beats += 1;
            self.next = self.beats as f64 * BEAT;
        }
        for g in 0..self.guests.len() {
            let Some((when, times, message)) = &self.guests[g].said else { continue };
            if now - when > 0.3 {
                let (times, mut message) = (*times, message.clone());
                if times >= 5 {
                    self.guests[g].said = None;
                    self.drop_guest(g, 15, now);
                } else {
                    self.guests[g].count += 1;
                    message.count = self.guests[g].count;
                    self.say_keys(g, message, times + 1, now);
                }
            }
        }
        std::mem::take(&mut self.out)
    }

    fn notice(&self, n: usize, waiting: Option<Vec<u16>>, now: f64) -> Notice<'_> {
        Notice {
            name: &self.networks[n].name,
            megahertz: self.networks[n].megahertz,
            is_guarded: !self.networks[n].passwords.is_empty(),
            waiting,
            micros: (now * 1e6).max(0.0) as u64,
            until_group: 0,
        }
    }

    fn tell(&mut self, n: usize, now: f64) {
        let has = |g: &(u16, &Guest)| g.1.network == n && !g.1.waiting.is_empty();
        let waiting = (1..).zip(&self.guests).filter(has).map(|g| g.0).collect();
        let own = self.networks[n].mac;
        let mut out = begin(BEACON, ALL, own, own);
        self.notice(n, Some(waiting), now).write(&mut out);
        self.send(out, n, now);
    }

    /// Hears a frame. `passwords` gives what a program may have as the password of a network with a name.
    /// Gives the Ethernet frame in it, if there is one.
    pub fn hear(
        &mut self,
        frame: &Frame,
        passwords: &mut dyn FnMut(&[u8]) -> Vec<String>,
    ) -> Option<Vec<u8>> {
        let b = &frame.bytes;
        if b.len() < 16 {
            return None;
        }
        let from = mac(&b[10..]);
        let at = frame.at + THINKS;
        if b[0] == ASK {
            self.answer(b, from, frame.megahertz, at, passwords);
            return None;
        }
        let near = |n: &Network| n.mac == mac(&b[4..]) && n.megahertz.abs_diff(frame.megahertz) < 5;
        let n = self.networks.iter().position(near)?;
        let g = self.guests.iter().position(|g| g.mac == from && g.network == n);
        if let Some(g) = g {
            let sleeps = b[1] & 0x10 != 0;
            self.guests[g].sleeps = sleeps;
            while !sleeps && let Some(frame) = self.guests[g].waiting.pop_front() {
                self.send(frame, n, at);
            }
        }
        let own = self.networks[n].mac;
        match (b[0], g) {
            (PROVE, _) => {
                self.guests.retain(|g| g.mac != from);
                self.guests.push(Guest {
                    mac: from,
                    network: n,
                    is_joined: false,
                    is_wrong: false,
                    has_asked: false,
                    keys: None,
                    nonce: [0; 32],
                    count: 0,
                    said: None,
                    number: 0,
                    heard: 0,
                    sleeps: false,
                    waiting: VecDeque::new(),
                });
                let mut out = begin(PROVE, from, own, own);
                // It proves nothing: everybody may go on.
                let is_open = b.get(24..26) == Some(&[0, 0]);
                out.extend([b[24], b[25], 2, 0, if is_open { 0 } else { 13 }, 0]);
                self.send(out, n, at);
            }
            (JOIN | JOIN_AGAIN, Some(g)) => {
                let kind = if b[0] == JOIN { JOINED } else { JOINED_AGAIN };
                let mut out = begin(kind, from, own, own);
                out.extend(self.notice(n, None, at).abilities());
                out.extend([0, 0, g as u8 + 1, 0xC0]);
                field(&mut out, 1, &SLOW_RATES);
                field(&mut out, 50, &FAST_RATES);
                self.send(out, n, at);
                self.guests[g].has_asked = true;
                if self.networks[n].passwords.is_empty() {
                    self.guests[g].is_joined = true;
                } else {
                    self.guests[g].nonce = self.random();
                    self.guests[g].count = 1;
                    let info = KeyMessage::PAIR | KeyMessage::ACK;
                    let nonce = self.guests[g].nonce;
                    let message =
                        KeyMessage { info, count: 1, nonce, proof: [0; 16], data: vec![] };
                    self.say_keys(g, message, 0, at + 2e-3);
                }
            }
            (JOIN | JOIN_AGAIN, None) => {
                let mut out = begin(DROP, from, own, own);
                out.extend([9, 0]);
                self.send(out, n, at);
            }
            (LEAVE | DROP, Some(g)) => {
                self.guests.remove(g);
            }
            (WAKE, Some(g)) => {
                if let Some(mut frame) = self.guests[g].waiting.pop_front() {
                    frame[1] |= u8::from(!self.guests[g].waiting.is_empty()) << 5;
                    self.send(frame, n, at);
                }
            }
            // Data, but not one that only says something about sleep.
            (kind, Some(g)) if kind & 0x4C == 8 => return self.data(g, b, at),
            _ => {}
        }
        None
    }

    fn answer(
        &mut self,
        b: &[u8],
        from: Mac,
        megahertz: u16,
        at: f64,
        passwords: &mut dyn FnMut(&[u8]) -> Vec<String>,
    ) {
        let wanted = find(b.get(24..).unwrap_or(&[]), 0).unwrap_or(&[]).to_vec();
        let is_new = !wanted.is_empty() && !self.networks.iter().any(|n| n.name == wanted);
        if is_new && self.settings.name.is_none() {
            let given = self.settings.password.clone().map(|p| vec![p]);
            self.add(&wanted, given.unwrap_or_else(|| passwords(&wanted)));
        }
        for n in 0..self.networks.len() {
            let own = &self.networks[n];
            let is_asked = wanted.is_empty() || wanted == own.name;
            if is_asked && own.megahertz.abs_diff(megahertz) < 5 {
                let mut out = begin(ANSWER, from, own.mac, own.mac);
                self.notice(n, None, at).write(&mut out);
                self.send(out, n, at);
            }
        }
    }

    fn drop_guest(&mut self, g: usize, why: u8, at: f64) {
        let (to, n) = (self.guests[g].mac, self.guests[g].network);
        let own = self.networks[n].mac;
        let mut out = begin(DROP, to, own, own);
        out.extend([why, 0]);
        self.send(out, n, at);
        self.guests[g].is_joined = false;
        self.guests[g].is_wrong = true;
    }

    fn say_keys(&mut self, g: usize, message: KeyMessage, times: u32, at: f64) {
        let guest = &mut self.guests[g];
        let has_proof = message.info & KeyMessage::PROOF != 0;
        let bytes = message.write(guest.keys.as_ref().filter(|_| has_proof).map(|k| &k.proves));
        guest.said = Some((at, times, message));
        let (to, n) = (guest.mac, guest.network);
        let own = self.networks[n].mac;
        let ethernet = [&to[..], &own, &KEYS.to_be_bytes(), &bytes].concat();
        self.send(wrap_data(&ethernet, own), n, at);
    }

    fn data(&mut self, g: usize, b: &[u8], at: f64) -> Option<Vec<u8>> {
        let n = self.guests[g].network;
        let plain = if b[1] & 0x40 != 0 {
            let number = keys::number_of(b)?;
            let guest = &mut self.guests[g];
            if number <= guest.heard {
                return None;
            }
            let plain = keys::open(&guest.keys?.guards, b)?;
            guest.heard = number;
            plain
        } else {
            b.to_vec()
        };
        let ethernet = unwrap_data(&plain)?;
        if ethernet[12..14] == KEYS.to_be_bytes() {
            self.hear_keys(g, &ethernet[14..], at);
            return None;
        }
        let is_guarded = !self.networks[n].passwords.is_empty();
        let is_right = self.guests[g].is_joined && is_guarded == (b[1] & 0x40 != 0);
        is_right.then_some(ethernet)
    }

    fn hear_keys(&mut self, g: usize, bytes: &[u8], at: f64) {
        let Some(message) = KeyMessage::read(bytes) else { return };
        let guest = &self.guests[g];
        let Some((_, _, said)) = &guest.said else { return };
        if message.count != said.count || message.info & KeyMessage::PROOF == 0 {
            return;
        }
        let n = guest.network;
        if said.info & KeyMessage::PROOF == 0 {
            // Its random number, and the proof that it knows the password.
            let (own, from, nonce) = (self.networks[n].mac, guest.mac, guest.nonce);
            let name = &self.networks[n].name;
            let of = |password: &String| {
                let key = keys::master(password, name);
                let pair = keys::pair(&key, [&own, &from], [&nonce, &message.nonce]);
                KeyMessage::is_by(bytes, &pair.proves).then_some(pair)
            };
            let Some(pair) = self.networks[n].passwords.iter().find_map(of) else {
                self.guests[g].is_wrong = true;
                return;
            };
            let mut data = GUARDED.to_vec();
            data.extend([0xDD, 22, 0, 0x0F, 0xAC, 1, 1, 0]);
            data.extend(self.networks[n].group);
            if data.len() % 8 != 0 {
                data.push(0xDD);
            }
            data.resize(data.len().next_multiple_of(8), 0);
            let guest = &mut self.guests[g];
            guest.is_wrong = false;
            guest.keys = Some(pair);
            guest.count += 1;
            let info = KeyMessage::PAIR
                | KeyMessage::INSTALL
                | KeyMessage::ACK
                | KeyMessage::PROOF
                | KeyMessage::SAFE
                | KeyMessage::HIDDEN;
            let data = keys::wrap(&pair.hides, &data);
            let message = KeyMessage { info, count: guest.count, nonce, proof: [0; 16], data };
            self.say_keys(g, message, 0, at);
        } else if guest.keys.is_some_and(|k| KeyMessage::is_by(bytes, &k.proves)) {
            self.guests[g].said = None;
            self.guests[g].is_joined = true;
        }
    }

    /// Sends an Ethernet frame to whoever it is for.
    pub fn give(&mut self, ethernet: &[u8], at: f64) {
        let to = mac(ethernet);
        for n in 0..self.networks.len() {
            let own = self.networks[n].mac;
            let frame = wrap_data(ethernet, own);
            let is_guarded = !self.networks[n].passwords.is_empty();
            let mut present = self.guests.iter_mut().filter(|g| g.network == n && g.is_joined);
            if to[0] & 1 != 0 {
                if present.next().is_none() {
                    continue;
                }
                let network = &mut self.networks[n];
                network.number += 1;
                let hidden = keys::protect(&network.group, &frame, network.number, 1);
                self.send(if is_guarded { hidden } else { frame }, n, at);
            } else if let Some(guest) = present.find(|g| g.mac == to) {
                guest.number += 1;
                let frame = match &guest.keys {
                    Some(k) => keys::protect(&k.guards, &frame, guest.number, 0),
                    None => frame,
                };
                if guest.sleeps {
                    if guest.waiting.len() < 64 {
                        guest.waiting.push_back(frame);
                    }
                } else {
                    self.send(frame, n, at);
                }
            }
        }
    }
}
