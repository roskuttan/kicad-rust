//! The router and the phone speak to each other as two strangers would: with frames, keys and addresses.

use ecad_air::net::{Net, ROUTER};
use ecad_air::phone::{PHONE, Phone, Step};
use ecad_air::router::Router;
use ecad_air::{Settings, frames};
use smoltcp::iface::{Config, Interface, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp;
use smoltcp::time::Instant;
use smoltcp::wire::{EthernetAddress, IpAddress, IpCidr};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};

const STEP: f64 = 1e-3;

/// A router with a phone in the place of a board.
struct Room {
    router: Router,
    phone: Phone,
    net: Net,
    now: f64,
    /// What came for the one who joined.
    came: Vec<Vec<u8>>,
}

impl Room {
    fn new(password: Option<&str>) -> Room {
        let settings = Settings {
            name: Some("Home".into()),
            password: password.map(str::to_owned),
            ..Settings::default()
        };
        let net = Net::new(false, 1.8e9);
        let router = Router::new(settings);
        Room { router, phone: Phone::default(), net, now: 0.0, came: Vec::new() }
    }

    fn run(&mut self, seconds: f64) {
        let end = self.now + seconds;
        while self.now < end {
            self.now += STEP;
            for frame in self.phone.go_on(self.now) {
                if let Some(ethernet) = self.router.hear(&frame, &mut |_| Vec::new()) {
                    self.net.hear(ethernet, self.now);
                }
            }
            for ethernet in self.net.go_on(self.now) {
                self.router.give(&ethernet, self.now);
            }
            for frame in self.router.go_on(self.now) {
                self.came.extend(self.phone.hear(&frame));
            }
        }
    }

    fn join(&mut self, passwords: &[&str]) -> Option<Step> {
        self.run(0.2);
        let to = self.phone.open.first().map(|o| o.mac);
        self.phone.join(to, passwords.iter().map(|p| (*p).to_owned()).collect(), self.now);
        self.run(8.0);
        self.phone.step().map(|s| s.1)
    }
}

const OWN: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 100);

#[test]
fn the_right_password_opens_the_network() {
    let mut room = Room::new(Some("correct horse"));
    assert_eq!(room.join(&["wrong horse", "correct horse"]), Some(Step::Joined));
    assert_eq!(room.phone.addresses(), Some([ROUTER, OWN]));
    assert!(room.router.guests[0].is_joined);

    let mut room = Room::new(Some("correct horse"));
    assert_eq!(room.join(&["wrong horse"]), Some(Step::Wrong));
    assert!(!room.router.guests.iter().any(|g| g.is_joined));

    let mut room = Room::new(None);
    assert_eq!(room.join(&[]), Some(Step::Joined));
    assert_eq!(room.phone.addresses(), Some([ROUTER, OWN]));
}

/// What a frame on the air says without its key.
#[test]
fn nobody_reads_it_on_the_air() {
    let mut room = Room::new(Some("correct horse"));
    room.join(&["correct horse"]);
    let secret = b"nobody else may read this";
    let ethernet = [&frames::ALL[..], &PHONE, &[0x88, 0xB5], secret].concat();
    room.phone.give(&ethernet, room.now);
    let out = room.phone.go_on(room.now);
    assert!(!out[0].bytes.windows(secret.len()).any(|w| w == secret));
    let heard = room.router.hear(&out[0], &mut |_| Vec::new());
    assert_eq!(heard.as_ref(), Some(&ethernet));
    // The same frame again is an attack.
    assert_eq!(room.router.hear(&out[0], &mut |_| Vec::new()), None);
}

/// The network card of a board: what comes and what goes.
#[derive(Default)]
struct Card {
    comes: Vec<Vec<u8>>,
    goes: Vec<Vec<u8>>,
}

struct Came(Vec<u8>);
struct Goes<'a>(&'a mut Vec<Vec<u8>>);

impl RxToken for Came {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl TxToken for Goes<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        self.0.push(vec![0; len]);
        f(self.0.last_mut().unwrap())
    }
}

impl Device for Card {
    type RxToken<'a> = Came;
    type TxToken<'a> = Goes<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Came, Goes<'_>)> {
        (!self.comes.is_empty()).then(|| (Came(self.comes.remove(0)), Goes(&mut self.goes)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Goes<'_>> {
        Some(Goes(&mut self.goes))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut all = DeviceCapabilities::default();
        (all.medium, all.max_transmission_unit) = (Medium::Ethernet, 1514);
        all
    }
}

/// A board that shows a web page. Its program only answers to its address, and sends everybody there.
#[test]
fn a_browser_opens_the_page_of_a_board() {
    let mut room = Room::new(Some("correct horse"));
    room.join(&["correct horse"]);
    let mut wire = Card::default();
    let config = Config::new(EthernetAddress(PHONE).into());
    let mut face = Interface::new(config, &mut wire, Instant::ZERO);
    face.update_ip_addrs(|all| all.push(IpCidr::new(IpAddress::Ipv4(OWN), 24)).unwrap());
    let some = || tcp::SocketBuffer::new(vec![0; 4096]);
    let mut sockets = SocketSet::new(Vec::new());
    let server = sockets.add(tcp::Socket::new(some(), some()));

    // It asks who has the address of the router, and so all know where it is.
    let mut ask = [&frames::ALL[..], &PHONE, &[8, 6, 0, 1, 8, 0, 6, 4, 0, 1], &PHONE].concat();
    ask.extend([OWN.octets(), [0; 4]].concat());
    ask.extend([&[0; 2][..], &ROUTER.octets()].concat());
    room.phone.give(&ask, room.now);
    room.run(0.01);
    let port = room.net.homes[0].page.unwrap();
    let browser = std::thread::spawn(move || {
        let mut line = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(line, "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nSec-Fetch-Mode: navigate\r\n\r\n").unwrap();
        let mut page = String::new();
        line.read_to_string(&mut page).unwrap();
        page
    });
    let mut asked = String::new();
    for _ in 0..20_000 {
        room.run(STEP);
        let at = Instant::from_micros((room.now * 1e6) as i64);
        wire.comes.append(&mut room.came);
        face.poll(at, &mut wire, &mut sockets);
        let socket = sockets.get_mut::<tcp::Socket>(server);
        if !socket.is_open() && asked.is_empty() {
            socket.listen(80).unwrap();
        }
        if socket.can_recv() {
            asked += &socket.recv(|b| (b.len(), String::from_utf8_lossy(b).into_owned())).unwrap();
            if asked.ends_with("\r\n\r\n") {
                let answer = format!("HTTP/1.1 302 Found\r\nLocation: http://{OWN}/setup\r\n\r\n");
                socket.send_slice(answer.as_bytes()).unwrap();
                socket.close();
            }
        }
        face.poll(at, &mut wire, &mut sockets);
        for out in wire.goes.drain(..) {
            room.phone.give(&out, room.now);
        }
        if browser.is_finished() {
            break;
        }
    }
    let page = browser.join().unwrap();
    assert!(asked.contains(&format!("Host: {OWN}\r\n")), "{asked}");
    assert!(!asked.contains("Sec-"), "{asked}");
    assert!(page.contains(&format!("Location: http://127.0.0.1:{port}/setup\r\n")), "{page}");
}

#[test]
fn what_a_program_may_not_reach_is_told() {
    let mut room = Room::new(None);
    room.join(&[]);
    // A question to a name server for example.com, as RFC 1035 writes it.
    let mut ask = vec![0, 7, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 7];
    ask.extend(b"example\x03com\0\0\x01\0\x01");
    let len = (8 + ask.len() as u16).to_be_bytes();
    let udp = [&[0xC0, 0, 0, 53, len[0], len[1], 0, 0][..], &ask].concat();
    let len = (20 + udp.len() as u16).to_be_bytes();
    let mut ip = vec![0x45, 0, len[0], len[1], 0, 0, 0, 0, 64, 17, 0, 0];
    ip.extend(OWN.octets());
    ip.extend(ROUTER.octets());
    let ethernet = [&ecad_air::net::ROUTER_MAC[..], &PHONE, &[8, 0], &ip, &udp].concat();
    room.phone.give(&ethernet, room.now);
    room.run(0.05);
    assert_eq!(room.net.wants, ["example.com"]);
    // There is no such name, says the answer.
    let answer = room.came.iter().find(|f| f.len() > 42 && f[23] == 17).unwrap();
    assert_eq!(answer[42..46], [0, 7, 0x81, 0x83]);
}
