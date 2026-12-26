//! Boards with Wi-Fi on a running board: what they send goes to a router and to each other, and back.

use super::Live;
use ecad_air::frames::{self, Mac};
use ecad_air::net::Net;
use ecad_air::phone::{Open, Step};
use ecad_air::{Settings, World};
use std::net::Ipv4Addr;
use std::sync::Arc;

/// How long the board runs between two looks at the air, in seconds, while someone uses it and while
/// nobody does.
const SOON: f64 = 0.5e-3;
const LATER: f64 = 10e-3;

/// What is on the air around the board.
#[derive(Default)]
pub(super) struct Air {
    settings: Settings,
    /// Is there once a chip uses it.
    world: Option<World>,
    talkers: Vec<Talker>,
}

/// A chip that sends, by the address that it uses.
#[derive(Clone, Debug)]
struct Talker {
    part: u32,
    mac: Mac,
    looks_for: Option<String>,
}

/// How a chip gets on with Wi-Fi.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Wireless {
    pub part: u32,
    pub does: Joins,
    /// A network that it opens itself.
    pub own: Option<Own>,
}

/// A network that a board opens.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Own {
    pub name: String,
    pub visit: Visit,
}

/// How far this computer is with joining it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Visit {
    Not,
    /// It only lets in who can do WPA3, which isn't simulated.
    Never,
    Comes,
    /// The password wasn't found in the program.
    Wrong,
    In {
        address: Ipv4Addr,
        page: Option<u16>,
    },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Joins {
    /// It has joined none, and may look for one with a name.
    Not(Option<String>),
    /// It doesn't know the password of this one.
    Wrong(String),
    Joined {
        name: String,
        address: Option<Ipv4Addr>,
        /// Where a browser on this computer finds the web page of the board: at this port of
        /// 127.0.0.1.
        page: Option<u16>,
    },
}

fn shown(name: &[u8]) -> String {
    String::from_utf8_lossy(name).into_owned()
}

fn visit(world: &World, open: &Open) -> Visit {
    let step = world.phone.step().filter(|s| s.0 == open.mac).map(|s| s.1);
    let home = || world.net.homes.iter().find(|h| h.mac == open.mac);
    match step {
        None if open.is_new => Visit::Never,
        None => Visit::Not,
        Some(Step::Wrong) => Visit::Wrong,
        Some(Step::Joined) => {
            home().map_or(Visit::Comes, |h| Visit::In { address: h.address, page: h.page })
        }
        Some(_) => Visit::Comes,
    }
}

impl Live {
    /// This computer joins the network that a chip opens, or leaves it. False if there is none.
    pub fn visit(&mut self, part: Option<u32>) -> bool {
        let now = self.time();
        let Some(world) = &mut self.air.world else { return false };
        let Some(part) = part else {
            world.visit(None, Vec::new(), now);
            return true;
        };
        let own = |o: &&Open| self.air.talkers.iter().any(|t| t.part == part && t.mac == o.mac);
        let Some(open) = world.phone.open.iter().find(own).cloned() else { return false };
        let brain = self.host.world.brains.iter().find(|b| b.part == part);
        let passwords = brain.map_or(Vec::new(), |b| b.passwords(&open.name));
        world.visit(Some(open.mac), passwords, now);
        true
    }

    /// Whether a chip on the board uses Wi-Fi, or did.
    pub fn has_wifi(&self) -> bool {
        self.air.world.is_some()
    }

    pub fn wifi(&self) -> &Settings {
        &self.air.settings
    }

    /// Changes the router. With another name or password all have to join again.
    pub fn set_wifi(&mut self, settings: Settings) {
        if let Some(world) = &mut self.air.world {
            world.set(settings.clone());
        }
        self.air.settings = settings;
    }

    /// The names of the networks that are there.
    pub fn networks(&self) -> Vec<String> {
        let all = self.air.world.iter().flat_map(|w| &w.router.networks);
        all.map(|n| shown(&n.name)).collect()
    }

    /// The places in the internet that programs wanted to reach while they may not.
    pub fn wanted(&self) -> &[String] {
        self.air.world.as_ref().map_or(&[], |w| &w.net.wants)
    }

    /// How the chips that use Wi-Fi get on.
    pub fn wireless(&self) -> Vec<Wireless> {
        let Some(world) = &self.air.world else { return Vec::new() };
        let brains = self.host.world.brains.iter().filter(|b| b.is_on_air());
        let of = |part: u32| {
            let own = || self.air.talkers.iter().filter(move |t| t.part == part);
            let guest = |mac: Mac| world.router.guests.iter().find(|g| g.mac == mac);
            let guests = || own().filter_map(|t| guest(t.mac));
            let name = |n: usize| shown(&world.router.networks[n].name);
            let does = if let Some(g) = guests().find(|g| g.is_joined) {
                let home = world.net.homes.iter().find(|h| h.mac == g.mac);
                let (address, page) = (home.map(|h| h.address), home.and_then(|h| h.page));
                Joins::Joined { name: name(g.network), address, page }
            } else if let Some(g) = guests().find(|g| g.is_wrong) {
                Joins::Wrong(name(g.network))
            } else {
                Joins::Not(own().find_map(|t| t.looks_for.clone()))
            };
            let open = world.phone.open.iter().find(|o| own().any(|t| t.mac == o.mac));
            Wireless {
                part,
                does,
                own: open.map(|o| Own { name: shown(&o.name), visit: visit(world, o) }),
            }
        };
        brains.map(|b| of(b.part)).collect()
    }

    /// The moment until which the board can run before the air is looked at again.
    pub(super) fn until_air(&self, end: f64) -> f64 {
        let brains = &self.host.world.brains;
        if brains.iter().any(|b| b.is_on_air()) {
            end.min(self.time() + SOON)
        } else if brains.iter().any(|b| b.has_radio()) {
            end.min(self.time() + LATER)
        } else {
            end
        }
    }

    /// Carries what was sent to those who hear it.
    pub(super) fn carry(&mut self) {
        let now = self.time();
        let Live { host, air, .. } = self;
        let brains = &mut host.world.brains;
        if air.world.is_none() {
            if !brains.iter().any(|b| b.is_on_air()) {
                return;
            }
            air.world = Some(World::new(air.settings.clone(), Net::today() - now));
        }
        let Some(world) = &mut air.world else { return };
        for b in 0..brains.len() {
            for frame in brains[b].sent(now) {
                air.talkers.hear(brains[b].part, &frame.bytes);
                for (o, other) in brains.iter_mut().enumerate() {
                    if o != b && other.is_on_air() {
                        other.catch(now, frame.clone());
                    }
                }
                world.hear(&frame, &mut |name| brains[b].passwords(name));
            }
        }
        for frame in world.go_on(now) {
            for brain in brains.iter_mut().filter(|b| b.is_on_air()) {
                brain.catch(now, frame.clone());
            }
        }
        // One without power is gone.
        let is_there = |part| brains.iter().any(|b| b.part == part && b.is_on_air());
        let gone = |t: &Talker| !is_there(t.part);
        for t in air.talkers.iter().filter(|t| gone(t)) {
            world.router.guests.retain(|g| g.mac != t.mac);
        }
        air.talkers.retain(|t| !gone(t));
        let near = world.macs().chain(air.talkers.iter().map(|t| t.mac));
        let near: Arc<[Mac]> = near.collect();
        for brain in brains.iter_mut() {
            brain.near(&near);
        }
    }
}

trait Hears {
    fn hear(&mut self, part: u32, bytes: &[u8]);
}

impl Hears for Vec<Talker> {
    /// Learns from a frame who sent it, and what it looks for.
    fn hear(&mut self, part: u32, b: &[u8]) {
        if b.len() < 16 {
            return;
        }
        let mac = frames::mac(&b[10..]);
        let known = self.iter().position(|t| t.mac == mac);
        let k = known.unwrap_or_else(|| {
            self.push(Talker { part, mac, looks_for: None });
            self.len() - 1
        });
        let name = |from: usize| {
            let name = frames::find(b.get(from..)?, 0)?;
            (!name.is_empty()).then(|| shown(name))
        };
        if b[0] == frames::ASK {
            self[k].looks_for = name(24).or(self[k].looks_for.take());
        }
    }
}
