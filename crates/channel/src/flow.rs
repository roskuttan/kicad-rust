//! What goes along the tracks of a signal while one part sends it: voltages, currents and charges. That is what
//! makes a board send noise into the air.

use crate::channel::NO_PLANE;
use crate::eye::Signal;
use crate::traffic::Traffic;
use ecad_advice::Advisor;
use ecad_advice::wiring::Wiring;
use ecad_board::{Board, NetId};
use ecad_intent::Duty;
use ecad_wave::{Complex, Node};
use std::f64::consts::TAU;

/// A signal with all that can send it.
pub struct Talk {
    signal: Signal,
}

/// Which of the two ways to go along a pair.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// To on one line and back on the other, as it is meant. Also for lines on their own.
    Meant,
    /// The same on both lines, as no sender is perfect.
    Together,
}

/// A piece of track.
#[derive(Clone, PartialEq, Debug)]
pub struct Flow {
    /// By its place in the wiring, and which of the tracks there.
    pub stretch: usize,
    pub track: usize,
    /// For each frequency the current from its first to its second end in amperes, and the charge on all of it
    /// in coulombs.
    pub at: Vec<[Complex; 2]>,
}

impl Talk {
    /// Each signal that `traffic` knows something about.
    pub fn all(
        advisor: &Advisor,
        board: &Board,
        traffic: impl Fn(NetId, Option<Duty>) -> Option<Traffic> + Sync,
    ) -> Vec<Talk> {
        Signal::all(advisor, board, &traffic).into_iter().map(|signal| Talk { signal }).collect()
    }

    /// One net, both of a pair, or several with small parts between them.
    pub fn nets(&self) -> &[NetId] {
        &self.signal.channel.nets
    }

    pub fn traffic(&self) -> &Traffic {
        &self.signal.traffic
    }

    pub fn wiring(&self) -> &Wiring {
        &self.signal.channel.wiring
    }

    pub fn is_pair(&self) -> bool {
        self.signal.ways.iter().any(|w| w.nets.len() == 2)
    }

    /// The parts that can send it.
    pub fn senders(&self) -> Vec<u32> {
        let mut out: Vec<u32> = self.signal.ways.iter().map(|w| w.from).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// What goes along each piece of track while this part sends one volt times [`Traffic::volts`], with no
    /// regard to how often it does.
    pub fn flows(&self, sender: u32, mode: Mode, hertz: &[f64]) -> Vec<Flow> {
        let (channel, traffic) = (&self.signal.channel, &self.signal.traffic);
        let Some(way) = self.signal.ways.iter().find(|w| w.from == sender) else { return Vec::new() };
        let amps = traffic.volts / traffic.ohms;
        let feed: Vec<(Node, f64)> = match (way.ports.as_slice(), way.nets.len()) {
            ([p, n, ..], 2) => {
                let other = if mode == Mode::Meant { -amps / 2.0 } else { amps / 2.0 };
                vec![(p.at, amps / 2.0), (n.at, other)]
            }
            ([p, ..], _) => vec![(p.at, amps)],
            _ => return Vec::new(),
        };
        let wiring = &channel.wiring;
        let places: Vec<(usize, usize)> =
            wiring.stretches.iter().enumerate().flat_map(|(i, s)| (0..s.points.len()).map(move |t| (i, t))).collect();
        let one = |s: &mut ecad_wave::Solved| {
            let volts = s.fed(&feed);
            let mut out: Vec<[Complex; 2]> = Vec::with_capacity(places.len());
            for (stretch, number) in wiring.stretches.iter().zip(&channel.stretches) {
                if let Some(number) = *number {
                    let amps = s.along(number, &volts);
                    out.extend(amps.iter().zip(s.held(number, &volts)).map(|(a, q)| [a[1], q]));
                    continue;
                }
                for e in &stretch.ends {
                    // As the line without loss that stands for it.
                    let [near, far] = e.map(|e| volts[channel.nodes[e]]);
                    let (sin, cos) = (TAU * s.hertz * stretch.length * NO_PLANE.1).sin_cos();
                    let by = Complex::new(0.0, -1.0 / (NO_PLANE.0 * sin.max(1e-9)));
                    let (cos, half) = (Complex::from(cos), Complex::from(0.5));
                    let (first, last) = ((near * cos - far) * by, (far * cos - near) * by);
                    out.push([(first - last) * half, (first + last) * Complex::new(0.0, -1.0 / (TAU * s.hertz))]);
                }
            }
            out
        };
        let Ok(all) = channel.network.with(&way.ports).each(hertz, one) else { return Vec::new() };
        let of = |i: usize| all.iter().map(|a| a[i]).collect();
        places.iter().enumerate().map(|(i, &(stretch, track))| Flow { stretch, track, at: of(i) }).collect()
    }
}
