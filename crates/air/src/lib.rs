//! What is on the air around a simulated board: a Wi-Fi router, the network behind it, and a phone that
//! joins networks which boards open themselves.

pub mod frames;
pub mod keys;
pub mod net;
pub mod phone;
pub mod router;

use ecad_mcu::Frame;
use frames::Mac;
use net::{Net, ROUTER_MAC};
use phone::{PHONE, Phone};
use router::Router;
pub use router::Settings;

/// Everything around a board that a Wi-Fi chip can reach.
pub struct World {
    pub router: Router,
    pub phone: Phone,
    pub net: Net,
}

impl World {
    /// `begun` is the time of day at the beginning, in seconds since 1970.
    pub fn new(settings: Settings, begun: f64) -> World {
        let net = Net::new(settings.has_internet, begun);
        World { router: Router::new(settings), phone: Phone::default(), net }
    }

    /// Changes the router. With another name or password it is another one, which all have to join again.
    pub fn set(&mut self, settings: Settings) {
        self.net.is_open = settings.has_internet;
        self.router.set(settings);
    }

    /// The phone joins the network of a board, or leaves the one that it is in.
    pub fn visit(&mut self, board: Option<Mac>, passwords: Vec<String>, now: f64) {
        if let Some((old, _)) = self.phone.step() {
            self.net.leave(old);
        }
        self.phone.join(board, passwords, now);
    }

    /// The addresses at which someone hears.
    pub fn macs(&self) -> impl Iterator<Item = Mac> {
        self.router.networks.iter().map(|n| n.mac).chain([PHONE])
    }

    /// Hears a frame of a board. `passwords` gives what its program may have as the password for a name.
    pub fn hear(&mut self, frame: &Frame, passwords: &mut dyn FnMut(&[u8]) -> Vec<String>) {
        if let Some(mut ethernet) = self.phone.hear(frame) {
            net::swap(&mut ethernet, PHONE, ROUTER_MAC);
            self.net.hear(ethernet, frame.at);
        }
        if let Some(ethernet) = self.router.hear(frame, passwords) {
            // Boards in the same network hear each other.
            let to = frames::mac(&ethernet);
            let is_other = |m: Mac| self.router.guests.iter().any(|g| g.is_joined && g.mac == m);
            if to[0] & 1 != 0 || is_other(to) {
                self.router.give(&ethernet, frame.at);
            }
            self.net.hear(ethernet, frame.at);
        }
    }

    /// Goes on up to a moment, and gives the frames that are on their way.
    pub fn go_on(&mut self, now: f64) -> Vec<Frame> {
        // The board at the other end of the phone's network is at home as soon as the phone has an address.
        let far = self.phone.step().map(|s| s.0);
        if let (Some(far), Some([board, own])) = (far, self.phone.addresses()) {
            self.net.visit(far, board, own);
        }
        for mut ethernet in self.net.go_on(now) {
            let to = frames::mac(&ethernet);
            if to != frames::ALL && Some(to) != far {
                self.router.give(&ethernet, now);
                continue;
            }
            if to == frames::ALL {
                self.router.give(&ethernet, now);
            }
            net::swap(&mut ethernet, ROUTER_MAC, PHONE);
            self.phone.give(&ethernet, now);
        }
        let mut out = self.router.go_on(now);
        out.extend(self.phone.go_on(now));
        out
    }
}
