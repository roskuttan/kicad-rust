//! What is behind the router: addresses, names, the time, and the way out to the internet.
//!
//! Nothing leaves this computer unless it is allowed. The way in is only open for this computer: a browser on
//! it can open the web page of a board.

use crate::frames::{ALL, Mac, mac};
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{ChecksumCapabilities, Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp;
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{EthernetAddress, IpAddress, IpCidr, IpEndpoint, IpListenEndpoint};
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time;

/// The router, as everything in its network sees it.
pub const ROUTER: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 1);
pub const ROUTER_MAC: Mac = [0x02, 0xEC, 0xAD, 0, 1, 0];
/// The computer on which a person opens the page of a board.
const COMPUTER: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 2);
/// The last number of the first address that it gives.
const FIRST: u8 = 100;
const HEAD: usize = 14;
/// So far the simulation may be ahead of the world outside, in seconds. A window runs it a picture at a time.
const LEAD: f64 = 0.025;

const ARP: [u8; 2] = [8, 6];
const IP: [u8; 2] = [8, 0];

/// Frames between the program and `smoltcp`, which does the hard part of TCP.
#[derive(Default)]
struct Wire {
    comes: VecDeque<Vec<u8>>,
    goes: Vec<Vec<u8>>,
}

struct Taken(Vec<u8>);
struct Given<'a>(&'a mut Vec<Vec<u8>>);

impl RxToken for Taken {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl TxToken for Given<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut out = vec![0; len];
        let result = f(&mut out);
        self.0.push(out);
        result
    }
}

impl Device for Wire {
    type RxToken<'a> = Taken;
    type TxToken<'a> = Given<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Taken, Given<'_>)> {
        Some((Taken(self.comes.pop_front()?), Given(&mut self.goes)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Given<'_>> {
        Some(Given(&mut self.goes))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut all = DeviceCapabilities::default();
        all.medium = Medium::Ethernet;
        all.max_transmission_unit = 1514;
        all.checksum = ChecksumCapabilities::default();
        all
    }
}

/// What a browser calls a board, and what the board calls itself. Some programs send everybody away who
/// calls them by another name.
struct Names {
    outside: String,
    board: String,
}

/// Puts a text in the place of another one.
fn instead(bytes: Vec<u8>, old: &str, new: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = &bytes[..];
    while let Some(at) =
        rest.windows(old.len()).position(|w| w.eq_ignore_ascii_case(old.as_bytes()))
    {
        out.extend(&rest[..at]);
        out.extend(new.as_bytes());
        rest = &rest[at + old.len()..];
    }
    if out.is_empty() {
        return bytes;
    }
    out.extend(rest);
    out
}

impl Names {
    /// Changes what a browser asks for.
    fn inwards(&self, bytes: Vec<u8>) -> Vec<u8> {
        let ends = bytes.windows(4).position(|w| w == b"\r\n\r\n");
        let is_question = bytes.first().is_some_and(u8::is_ascii_uppercase);
        let Some(ends) = ends.filter(|_| is_question) else { return bytes };
        let mut out = Vec::with_capacity(bytes.len());
        for line in bytes[..ends].split_inclusive(|b| *b == b'\n') {
            // A browser says more to its own computer than to a board in the house, and small boards refuse
            // long questions.
            let is_extra = |head: &str| {
                line.get(..head.len()).is_some_and(|l| l.eq_ignore_ascii_case(head.as_bytes()))
            };
            if !["sec-ch-", "sec-fetch-"].iter().any(|h| is_extra(h)) {
                out.extend(line);
            }
        }
        if out.ends_with(b"\r\n") {
            out.truncate(out.len() - 2);
        }
        let changed = ["\r\nHost: ", "\r\nOrigin: http://", "\r\nReferer: http://"];
        let mut out = changed.iter().fold(out, |b, head| {
            instead(b, &format!("{head}{}", self.outside), &format!("{head}{}", self.board))
        });
        out = instead(out, "gzip, deflate, br, zstd\r\n", "gzip, deflate\r\n");
        out.extend(&bytes[ends..]);
        out
    }

    /// Changes where the board sends it.
    fn outwards(&self, bytes: Vec<u8>) -> Vec<u8> {
        let head = "\r\nLocation: http://";
        instead(bytes, &format!("{head}{}", self.board), &format!("{head}{}", self.outside))
    }
}

/// A connection between a board and something on this computer or in the internet.
struct Line {
    socket: SocketHandle,
    outside: TcpStream,
    /// A browser asked for the page of a board.
    is_page: bool,
    names: Option<Names>,
    /// What is on its way to the board, and from it.
    up: Vec<u8>,
    down: Vec<u8>,
    has_begun: bool,
    is_ending: bool,
}

/// Someone on a board calls a place in the internet. The first message waits until that place answers.
struct Call {
    from: SocketAddrV4,
    to: SocketAddrV4,
    first: Vec<u8>,
    answer: Receiver<Option<TcpStream>>,
}

/// A question for the address of a name.
struct Question {
    frame: Vec<u8>,
    answer: Receiver<Option<Ipv4Addr>>,
}

/// Messages without a connection.
struct Talk {
    from: SocketAddrV4,
    mac: Mac,
    to: SocketAddrV4,
    outside: UdpSocket,
    last: f64,
}

/// A board in the network.
pub struct Home {
    pub mac: Mac,
    pub address: Ipv4Addr,
    /// The address of this computer beside it, in a network that the board opened.
    pub beside: Option<Ipv4Addr>,
    /// Where a browser on this computer finds its page.
    pub page: Option<u16>,
    door: Option<TcpListener>,
}

pub struct Net {
    /// Whether boards may reach the internet.
    pub is_open: bool,
    /// What programs asked for and didn't get, as they may not reach the internet.
    pub wants: Vec<String>,
    pub homes: Vec<Home>,
    leases: Vec<Mac>,
    /// The time of day at the beginning, in seconds since 1970.
    begun: f64,
    face: Interface,
    wire: Wire,
    sockets: SocketSet<'static>,
    lines: Vec<Line>,
    calls: Vec<Call>,
    questions: Vec<Question>,
    talks: Vec<Talk>,
    port: u16,
    /// A moment of this computer and the one of the simulation that belongs to it.
    pace: Option<(time::Instant, f64)>,
}

fn moment(now: f64) -> Instant {
    Instant::from_micros((now * 1e6) as i64)
}

fn address(bytes: &[u8]) -> Ipv4Addr {
    Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3])
}

fn word(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

/// The sum that IP, UDP and ICMP use.
fn sum(pieces: &[&[u8]]) -> u16 {
    let add = |all: u32, p: &[u8]| {
        all + p
            .chunks(2)
            .map(|c| u32::from(c[0]) << 8 | c.get(1).map_or(0, |b| u32::from(*b)))
            .sum::<u32>()
    };
    let mut all = pieces.iter().fold(0, |all, p| add(all, p));
    while all > 0xFFFF {
        all = (all >> 16) + (all & 0xFFFF);
    }
    !(all as u16)
}

/// An Ethernet frame with IP in it.
fn packet(to: Mac, kind: u8, from: Ipv4Addr, address: Ipv4Addr, body: &[u8]) -> Vec<u8> {
    let mut head = vec![0x45, 0];
    head.extend((20 + body.len() as u16).to_be_bytes());
    head.extend([0, 0, 0x40, 0, 64, kind, 0, 0]);
    head.extend(from.octets());
    head.extend(address.octets());
    let check = sum(&[&head]).to_be_bytes();
    head[10..12].copy_from_slice(&check);
    [&to[..], &ROUTER_MAC, &IP, &head, body].concat()
}

fn datagram(to: Mac, from: SocketAddrV4, at: SocketAddrV4, body: &[u8]) -> Vec<u8> {
    let len = (8 + body.len() as u16).to_be_bytes();
    let mut head = [from.port().to_be_bytes(), at.port().to_be_bytes(), len, [0, 0]].concat();
    let (a, b) = (from.ip().octets(), at.ip().octets());
    let check = match sum(&[&a, &b, &[0, 17], &len, &head, body]) {
        0 => 0xFFFF,
        c => c,
    };
    head[6..8].copy_from_slice(&check.to_be_bytes());
    packet(to, 17, *from.ip(), *at.ip(), &[&head, body].concat())
}

/// The name in a question to a name server, what kind of answer it wants, and where the question ends.
fn question(b: &[u8]) -> Option<(String, u16, usize)> {
    let (mut name, mut at) = (String::new(), 12);
    loop {
        let len = usize::from(*b.get(at)?);
        if len == 0 {
            break;
        }
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(std::str::from_utf8(b.get(at + 1..at + 1 + len)?).ok()?);
        at += 1 + len;
    }
    (b.len() >= at + 5).then(|| (name.to_lowercase(), word(b, at + 1), at + 5))
}

/// An answer to a question. Without an address there is no such name.
fn reply(b: &[u8], end: usize, is_known: bool, address: Option<Ipv4Addr>) -> Vec<u8> {
    let mut out = b[..end].to_vec();
    out[2] = 0x80 | b[2] & 1;
    out[3] = 0x80 | if is_known { 0 } else { 3 };
    out[4..12].copy_from_slice(&[0, 1, 0, u8::from(address.is_some()), 0, 0, 0, 0]);
    if let Some(a) = address {
        out.extend([0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
        out.extend(a.octets());
    }
    out
}

/// A question for an address (DHCP), or the wish to have one that was offered.
pub(crate) fn ask_address(from: Mac, wanted: Option<Ipv4Addr>) -> Vec<u8> {
    let mut out = vec![0; 240];
    out[..4].copy_from_slice(&[1, 1, 6, 0]);
    out[4..8].copy_from_slice(&from[2..]);
    // The answer may go to all.
    out[10] = 0x80;
    out[28..34].copy_from_slice(&from);
    out[236..].copy_from_slice(&[99, 130, 83, 99]);
    out.extend([53, 1, if wanted.is_some() { 3 } else { 1 }]);
    if let Some(wanted) = wanted {
        out.extend([50, 4]);
        out.extend(wanted.octets());
    }
    out.extend([55, 3, 1, 3, 6, 255]);
    let a = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 68);
    let b = SocketAddrV4::new(Ipv4Addr::BROADCAST, 67);
    let mut out = datagram(ALL, a, b, &out);
    out[6..12].copy_from_slice(&from);
    out
}

/// The answer to it, with the address and that of who gives it: 2 offers it, 5 gives it, 6 refuses it.
pub(crate) fn given_address(ethernet: &[u8]) -> Option<(u8, Ipv4Addr, Ipv4Addr)> {
    let body = ethernet.get(HEAD..)?;
    if ethernet[12..14] != IP || *body.get(9)? != 17 {
        return None;
    }
    let rest = body.get(usize::from(body[0] & 15) * 4..)?;
    if rest.len() < 8 + 243 || word(rest, 2) != 68 {
        return None;
    }
    let b = &rest[8..];
    let kind = crate::frames::find(b.get(240..)?, 53)?;
    Some((*kind.first()?, address(&b[16..]), address(&body[12..])))
}

/// Changes who an Ethernet frame is from or for, also within a question for an address of a card (ARP).
pub(crate) fn swap(ethernet: &mut [u8], from: Mac, to: Mac) {
    let places: &[usize] = if ethernet[12..14] == ARP { &[0, 6, 22, 32] } else { &[0, 6] };
    for &at in places {
        if ethernet.get(at..at + 6) == Some(&from[..]) {
            ethernet[at..at + 6].copy_from_slice(&to);
        }
    }
}

/// Names of clocks. The router answers those itself, so that every board knows the time.
fn is_clock(name: &str) -> bool {
    name.contains("ntp") || name.starts_with("time.") || name.ends_with(".time")
}

impl Net {
    /// `begun` is the time of day at which the simulation begins, in seconds since 1970.
    pub fn new(is_open: bool, begun: f64) -> Net {
        let mut wire = Wire::default();
        let config = Config::new(EthernetAddress(ROUTER_MAC).into());
        let mut face = Interface::new(config, &mut wire, Instant::ZERO);
        let own = IpAddress::Ipv4(ROUTER);
        // Everything is next to it, whatever addresses a program gives itself, and it speaks for everybody.
        face.update_ip_addrs(|all| {
            let _ = all.push(IpCidr::new(own, 0));
        });
        face.set_any_ip(true);
        let _ = face.routes_mut().add_default_ipv4_route(ROUTER);
        Net {
            is_open,
            wants: Vec::new(),
            homes: Vec::new(),
            leases: Vec::new(),
            begun,
            face,
            wire,
            sockets: SocketSet::new(Vec::new()),
            lines: Vec::new(),
            calls: Vec::new(),
            questions: Vec::new(),
            talks: Vec::new(),
            port: 0,
            pace: None,
        }
    }

    /// The time of day by which this computer goes, for `new`.
    pub fn today() -> f64 {
        time::UNIX_EPOCH.elapsed().map_or(0.0, |t| t.as_secs_f64())
    }

    fn want(&mut self, what: String) {
        if !self.wants.contains(&what) && self.wants.len() < 32 {
            self.wants.push(what);
        }
    }

    /// Takes an Ethernet frame from a board.
    pub fn hear(&mut self, frame: Vec<u8>, now: f64) {
        if frame.len() < HEAD + 20 {
            return;
        }
        let (from, body) = (mac(&frame[6..]), &frame[HEAD..]);
        if frame[12..14] == ARP {
            self.hear_arp(from, &frame);
            return;
        }
        let head = usize::from(body[0] & 15) * 4;
        let len = usize::from(word(body, 2));
        if frame[12..14] != IP || body[0] >> 4 != 4 || head < 20 || len < head || body.len() < len {
            return;
        }
        // Pieces of a large packet aren't put together.
        if word(body, 6) & 0x3FFF != 0 {
            return;
        }
        let (sender, to, kind) = (address(&body[12..]), address(&body[16..]), body[9]);
        self.lives(from, sender);
        let rest = &body[head..len];
        match kind {
            1 if rest.len() >= 8 && rest[0] == 8 => {
                // Only the router itself answers, as nobody can say whether the others are there.
                let is_own =
                    to == ROUTER || to == COMPUTER || self.homes.iter().any(|h| h.address == to);
                let mut out = if is_own {
                    rest.to_vec()
                } else {
                    [&[3, 1, 0, 0, 0, 0, 0, 0], &body[..head + 8]].concat()
                };
                out[0] = if is_own { 0 } else { 3 };
                out[2..4].fill(0);
                let check = sum(&[&out]).to_be_bytes();
                out[2..4].copy_from_slice(&check);
                let speaker = if is_own { to } else { ROUTER };
                self.wire.goes.push(packet(from, 1, speaker, sender, &out));
            }
            6 if rest.len() >= 20 => {
                let is_first = rest[13] & 0x12 == 2;
                let a = SocketAddrV4::new(sender, word(rest, 0));
                let b = SocketAddrV4::new(to, word(rest, 2));
                if is_first && to != ROUTER && to != COMPUTER {
                    self.call(a, b, frame);
                } else {
                    self.wire.comes.push_back(frame);
                }
            }
            17 if rest.len() >= 8 => {
                let a = SocketAddrV4::new(sender, word(rest, 0));
                let b = SocketAddrV4::new(to, word(rest, 2));
                let data = rest[8..].to_vec();
                self.hear_datagram(from, a, b, &data, frame, now);
            }
            _ => {}
        }
    }

    /// This computer is in the network of a board, with an address of its own.
    pub fn visit(&mut self, board: Mac, at: Ipv4Addr, own: Ipv4Addr) {
        if !self.homes.iter().any(|h| h.mac == board && h.beside == Some(own)) {
            self.lives(board, at);
        }
        let home = self.homes.iter_mut().find(|h| h.mac == board);
        home.into_iter().for_each(|h| h.beside = Some(own));
    }

    /// A board is gone.
    pub fn leave(&mut self, board: Mac) {
        self.homes.retain(|h| h.mac != board);
    }

    fn lives(&mut self, mac: Mac, address: Ipv4Addr) {
        if address.is_unspecified() {
            return;
        }
        if let Some(home) = self.homes.iter_mut().find(|h| h.mac == mac) {
            home.address = address;
            return;
        }
        let door = (8080..8100).chain([0]).find_map(|p| {
            let door = TcpListener::bind((Ipv4Addr::LOCALHOST, p)).ok()?;
            door.set_nonblocking(true).ok()?;
            Some(door)
        });
        let page = door.as_ref().and_then(|d| d.local_addr().ok()).map(|a| a.port());
        self.homes.push(Home { mac, address, beside: None, page, door });
    }

    fn hear_arp(&mut self, from: Mac, frame: &[u8]) {
        let b = &frame[HEAD..];
        if b.len() < 28 || b[7] != 1 {
            self.wire.comes.push_back(frame.to_vec());
            return;
        }
        let (asks, wanted) = (address(&b[14..]), address(&b[24..]));
        self.lives(from, asks);
        // A board asks whether its own address is free: nobody answers. Others speak for themselves.
        let is_other = self.homes.iter().any(|h| h.address == wanted);
        if asks.is_unspecified() || asks == wanted || is_other {
            return;
        }
        let mut out =
            [&from[..], &ROUTER_MAC, &ARP, &[0, 1, 8, 0, 6, 4, 0, 2], &ROUTER_MAC].concat();
        out.extend(wanted.octets());
        out.extend(from);
        out.extend(asks.octets());
        self.wire.goes.push(out);
    }

    fn hear_datagram(
        &mut self,
        from: Mac,
        a: SocketAddrV4,
        b: SocketAddrV4,
        data: &[u8],
        frame: Vec<u8>,
        now: f64,
    ) {
        match b.port() {
            67 => self.give_address(from, data),
            53 => {
                let Some((name, kind, end)) = question(data) else { return };
                let is_local = name.ends_with(".local") || name.ends_with(".arpa");
                let answer = match kind {
                    1 if is_clock(&name) => Some(Some(ROUTER)),
                    1 if is_local => Some(None),
                    1 if self.is_open => None,
                    1 => {
                        self.want(name.clone());
                        Some(None)
                    }
                    // Only the older kind of addresses is simulated.
                    _ => {
                        let out = reply(data, end, true, None);
                        self.wire.goes.push(datagram(from, b, a, &out));
                        return;
                    }
                };
                if let Some(answer) = answer {
                    let out = reply(data, end, answer.is_some(), answer);
                    self.wire.goes.push(datagram(from, b, a, &out));
                    return;
                }
                let (says, answer) = channel();
                std::thread::spawn(move || {
                    let mut all = (name.as_str(), 0).to_socket_addrs().ok().into_iter().flatten();
                    let first = all.find_map(|a| match a.ip() {
                        std::net::IpAddr::V4(a) => Some(a),
                        std::net::IpAddr::V6(_) => None,
                    });
                    let _ = says.send(first);
                });
                self.questions.push(Question { frame, answer });
            }
            123 if data.len() >= 48 => {
                let time = self.begun + now + 2_208_988_800.0;
                let stamp = ((time.floor() as u64) << 32 | (time.fract() * 4_294_967_296.0) as u64)
                    .to_be_bytes();
                let mut out = vec![0x24, 2, 6, 0xEC, 0, 0, 0, 0, 0, 0, 0, 0];
                out.extend(ROUTER.octets());
                out.extend(stamp);
                out.extend(&data[40..48]);
                out.extend(stamp);
                out.extend(stamp);
                self.wire.goes.push(datagram(from, b, a, &out));
            }
            _ if b.ip().is_broadcast() || b.ip().is_multicast() || *b.ip() == ROUTER => {}
            _ if !self.is_open => self.want(b.to_string()),
            _ => {
                let known = self.talks.iter().position(|t| t.from == a && t.to == b);
                let k = known.or_else(|| {
                    let outside = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
                    outside.connect(b).ok()?;
                    outside.set_nonblocking(true).ok()?;
                    self.talks.push(Talk { from: a, mac: from, to: b, outside, last: now });
                    Some(self.talks.len() - 1)
                });
                if let Some(k) = k {
                    self.talks[k].last = now;
                    let _ = self.talks[k].outside.send(data);
                }
            }
        }
    }

    /// The part of the router that gives out addresses (DHCP).
    fn give_address(&mut self, from: Mac, b: &[u8]) {
        if b.len() < 241 || b[0] != 1 {
            return;
        }
        let mut options = &b[240..];
        let mut kind = 0;
        while let [n, rest @ ..] = options {
            match (n, rest) {
                (0, _) => options = rest,
                (255, _) | (_, []) => break,
                (_, [len, rest @ ..]) => {
                    if *n == 53 {
                        kind = rest.first().copied().unwrap_or(0);
                    }
                    options = rest.get(usize::from(*len)..).unwrap_or(&[]);
                }
            }
        }
        let answer = match kind {
            1 => 2,
            3 => 5,
            _ => return,
        };
        let known = self.leases.iter().position(|m| *m == from).unwrap_or_else(|| {
            self.leases.push(from);
            self.leases.len() - 1
        });
        let own = Ipv4Addr::new(192, 168, 1, FIRST.saturating_add(known as u8));
        let mut out = b[..240].to_vec();
        out[0] = 2;
        out[16..20].copy_from_slice(&own.octets());
        out[20..24].copy_from_slice(&ROUTER.octets());
        out[44..236].fill(0);
        let me = ROUTER.octets();
        out.extend([53, 1, answer, 54, 4]);
        out.extend(me);
        // Its address is good for a day.
        out.extend([51, 4, 0, 1, 0x51, 0x80, 1, 4, 255, 255, 255, 0, 3, 4]);
        out.extend(me);
        out.extend([6, 4]);
        out.extend(me);
        out.extend([42, 4]);
        out.extend(me);
        out.push(255);
        let to_all = b[10] & 0x80 != 0;
        let to = if to_all { (ALL, Ipv4Addr::BROADCAST) } else { (from, own) };
        let (a, b) = (SocketAddrV4::new(ROUTER, 67), SocketAddrV4::new(to.1, 68));
        self.wire.goes.push(datagram(to.0, a, b, &out));
    }

    fn call(&mut self, from: SocketAddrV4, to: SocketAddrV4, first: Vec<u8>) {
        if self.homes.iter().any(|h| h.address == *to.ip())
            || self.calls.iter().any(|c| c.from == from && c.to == to)
        {
            return;
        }
        if !self.is_open {
            self.want(to.to_string());
            // Nobody listens there, so it is told that it can't connect.
            self.wire.comes.push_back(first);
            return;
        }
        let (says, answer) = channel();
        std::thread::spawn(move || {
            let line = TcpStream::connect_timeout(&to.into(), time::Duration::from_secs(15)).ok();
            let _ = says.send(line.filter(|l| l.set_nonblocking(true).is_ok()));
        });
        self.calls.push(Call { from, to, first, answer });
    }

    fn socket() -> tcp::Socket<'static> {
        let some = || tcp::SocketBuffer::new(vec![0; 32 << 10]);
        let mut socket = tcp::Socket::new(some(), some());
        socket.set_timeout(Some(Duration::from_secs(60)));
        socket.set_nagle_enabled(false);
        socket.set_ack_delay(None);
        socket
    }

    /// Whether something outside of the simulation takes part, so that it may not run ahead.
    pub fn is_waiting(&self) -> bool {
        !(self.lines.is_empty()
            && self.calls.is_empty()
            && self.questions.is_empty()
            && self.talks.is_empty())
    }

    /// Keeps the simulation from being quicker than the world outside, as long as that takes part.
    fn keep_pace(&mut self, now: f64) {
        if !self.is_waiting() {
            self.pace = None;
            return;
        }
        let (real, simulated) = *self.pace.get_or_insert((time::Instant::now(), now));
        let ahead = now - simulated - real.elapsed().as_secs_f64();
        if ahead > LEAD {
            std::thread::sleep(time::Duration::from_secs_f64(ahead - LEAD));
        } else if ahead < 0.0 {
            self.pace = Some((time::Instant::now(), now));
        }
    }

    /// Goes on up to a moment, and gives the Ethernet frames for the boards.
    pub fn go_on(&mut self, now: f64) -> Vec<Vec<u8>> {
        self.keep_pace(now);
        self.look_for_answers();
        self.open_doors();
        self.face.poll(moment(now), &mut self.wire, &mut self.sockets);
        self.move_data();
        self.face.poll(moment(now), &mut self.wire, &mut self.sockets);
        let mut goes = std::mem::take(&mut self.wire.goes);
        let mut buffer = [0; 1472];
        self.talks.retain_mut(|t| {
            while let Ok(len) = t.outside.recv(&mut buffer) {
                goes.push(datagram(t.mac, t.to, t.from, &buffer[..len]));
                t.last = now;
            }
            now - t.last < 30.0
        });
        goes
    }

    fn look_for_answers(&mut self) {
        for q in std::mem::take(&mut self.questions) {
            let address = match q.answer.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.questions.push(q);
                    continue;
                }
                answer => answer.ok().flatten(),
            };
            let body = &q.frame[HEAD..];
            let rest = &body[usize::from(body[0] & 15) * 4..];
            let a = SocketAddrV4::new(crate::net::address(&body[12..]), word(rest, 0));
            let b = SocketAddrV4::new(crate::net::address(&body[16..]), word(rest, 2));
            if let Some((_, _, end)) = question(&rest[8..]) {
                let out = reply(&rest[8..], end, address.is_some(), address);
                self.wire.goes.push(datagram(mac(&q.frame[6..]), b, a, &out));
            }
        }
        for c in std::mem::take(&mut self.calls) {
            let line = match c.answer.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.calls.push(c);
                    continue;
                }
                answer => answer.ok().flatten(),
            };
            if let Some(outside) = line {
                let mut socket = Net::socket();
                let at =
                    IpListenEndpoint { addr: Some(IpAddress::Ipv4(*c.to.ip())), port: c.to.port() };
                if socket.listen(at).is_ok() {
                    let socket = self.sockets.add(socket);
                    self.lines.push(Line {
                        socket,
                        outside,
                        is_page: false,
                        names: None,
                        up: Vec::new(),
                        down: Vec::new(),
                        has_begun: false,
                        is_ending: false,
                    });
                }
            }
            self.wire.comes.push_back(c.first);
        }
    }

    /// A browser on this computer wants the page of a board.
    fn open_doors(&mut self) {
        for home in &self.homes {
            let Some(door) = &home.door else { continue };
            while let Ok((outside, _)) = door.accept() {
                if outside.set_nonblocking(true).is_err() {
                    continue;
                }
                let mut socket = Net::socket();
                self.port = (self.port + 1) % 16_000;
                let to = IpEndpoint::new(IpAddress::Ipv4(home.address), 80);
                let from = IpEndpoint::new(
                    IpAddress::Ipv4(home.beside.unwrap_or(COMPUTER)),
                    49_152 + self.port,
                );
                if socket.connect(self.face.context(), to, from).is_ok() {
                    let socket = self.sockets.add(socket);
                    self.lines.push(Line {
                        socket,
                        outside,
                        is_page: true,
                        names: Some(Names {
                            outside: format!("127.0.0.1:{}", home.page.unwrap_or(0)),
                            board: home.address.to_string(),
                        }),
                        up: Vec::new(),
                        down: Vec::new(),
                        has_begun: false,
                        is_ending: false,
                    });
                }
            }
        }
    }

    fn move_data(&mut self) {
        let sockets = &mut self.sockets;
        self.lines.retain_mut(|line| {
            let socket = sockets.get_mut::<tcp::Socket>(line.socket);
            line.has_begun |= socket.may_send();
            let mut is_broken = false;
            while !is_broken && (socket.can_recv() || !line.down.is_empty()) {
                if line.down.is_empty() {
                    let taken = socket.recv(|bytes| (bytes.len(), bytes.to_vec())).unwrap_or_default();
                    line.down = match &line.names {
                        Some(names) => names.outwards(taken),
                        None => taken,
                    };
                }
                match line.outside.write(&line.down) {
                    Ok(some) => drop(line.down.drain(..some)),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => is_broken = true,
                }
            }
            if line.has_begun && !line.is_ending && !socket.may_recv() && line.down.is_empty() {
                let _ = line.outside.shutdown(std::net::Shutdown::Write);
                line.is_ending = true;
            }
            while !is_broken && socket.can_send() {
                if line.up.is_empty() {
                    let mut taken = vec![0; 16 << 10];
                    match line.outside.read(&mut taken) {
                        Ok(0) => {
                            socket.close();
                            break;
                        }
                        Ok(some) => taken.truncate(some),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(_) => {
                            is_broken = true;
                            break;
                        }
                    }
                    line.up = match &line.names {
                        Some(names) => names.inwards(taken),
                        None => taken,
                    };
                }
                let some = socket.send_slice(&line.up).unwrap_or(line.up.len());
                line.up.drain(..some);
            }
            if is_broken {
                socket.abort();
            }
            let is_done = !socket.is_open() || socket.state() == tcp::State::TimeWait;
            if is_done {
                if line.is_page && !line.has_begun {
                    let text = "The program on this board shows no web page (nothing answers at port 80).";
                    let head = "HTTP/1.1 502 No page\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close";
                    let _ = write!(line.outside, "{head}\r\nContent-Length: {}\r\n\r\n{text}", text.len());
                }
                sockets.remove(line.socket);
            }
            !is_done
        });
    }
}
