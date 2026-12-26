//! What is on the air around a simulated board: a Wi-Fi router, and the network behind it.

pub mod frames;
pub mod keys;
pub mod net;
pub mod router;

use ecad_mcu::Frame;
use frames::Mac;
use net::Net;
use router::Router;
pub use router::Settings;

/// Everything around a board that a Wi-Fi chip can reach.
pub struct World {
    pub router: Router,
    pub net: Net,
}

impl World {
    /// `begun` is the time of day at the beginning, in seconds since 1970.
    pub fn new(settings: Settings, begun: f64) -> World {
        let net = Net::new(settings.has_internet, begun);
        World { router: Router::new(settings), net }
    }

    /// Changes the router. With another name or password it is another one, which all have to join again.
    pub fn set(&mut self, settings: Settings) {
        self.net.is_open = settings.has_internet;
        self.router.set(settings);
    }

    /// Hears a frame of a board. `passwords` gives what its program may have as the password for a name.
    pub fn hear(&mut self, frame: &Frame, passwords: &mut dyn FnMut(&[u8]) -> Vec<String>) {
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
        for ethernet in self.net.go_on(now) {
            self.router.give(&ethernet, now);
        }
        self.router.go_on(now)
    }
}
