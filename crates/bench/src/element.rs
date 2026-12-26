//! What the circuit consists of, and how it is written for the simulator.

use crate::cell::FULL;
use crate::figures::Loss;
use crate::view::View;
use ecad_board::NetId;
use ecad_roles::{NetKind, PadRef};
use std::collections::HashMap;
use std::fmt::Write;

/// Where a terminal of an element is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum End {
    Pad(PadRef),
    /// On a net, but not at a pad of the part.
    Net(NetId),
    Ground,
}

impl End {
    pub fn net(self, view: &View) -> Option<NetId> {
        match self {
            End::Pad(r) => Some(view.net(r)).filter(|&n| n != NetId::NONE),
            End::Net(net) => Some(net),
            End::Ground => None,
        }
    }

    /// How much the voltage at this pad differs from that of its net, if it has a node of its own.
    pub(crate) fn drop(self, view: &View, drops: &HashMap<PadRef, f64>) -> Option<f64> {
        let End::Pad(r) = self else { return None };
        self.net(view)?;
        drops.get(&r).copied().filter(|v| v.abs() > 1e-7)
    }

    /// All grounds are one node: they are joined somewhere, if only inside of a chip.
    pub(crate) fn node(self, view: &View, drops: &HashMap<PadRef, f64>) -> String {
        if let (Some(_), End::Pad(r)) = (self.drop(view, drops), self) {
            return format!("d{}x{}", r.part, r.pad);
        }
        match (self.net(view), self) {
            (Some(net), _) if view.roles.kind(net) == NetKind::Ground => "0".to_owned(),
            (Some(net), _) => format!("n{}", net.0),
            (None, End::Pad(r)) => format!("p{}x{}", r.part, r.pad),
            (None, _) => "0".to_owned(),
        }
    }
}

/// How a diode conducts.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Curve {
    Silicon,
    Schottky,
    /// A diode inside of a chip that hardly loses anything.
    Ideal,
    /// Light, with the voltage at 10 mA.
    Light(f64),
    /// Holds this voltage backwards.
    Zener(f64),
}

/// What an element does. The comments name its terminals.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Does {
    /// Both sides.
    Resistor { ohms: f64 },
    /// Input, output. For a supply, and switched on.
    Switch { ohms: f64 },
    /// Both sides.
    Capacitor { farads: f64 },
    /// Both sides.
    Coil { henries: f64, ohms: f64 },
    /// Anode, cathode.
    Diode(Curve),
    /// Collector, base, emitter.
    Bipolar { is_npn: bool },
    /// Drain, gate, source.
    Field { is_n: bool, starts: f64, ohms: f64 },
    /// Supply, ground. Takes this current at this voltage.
    Load { normal: f64, most: f64, volts: f64 },
    /// Input, output, ground, and where it looks at its output. `ohms`: what it resists when it is
    /// wide open.
    Linear { volts: f64, drop: f64, ohms: f64 },
    /// The same, and where the current of its input goes back if that is somewhere else. `is_up`: whether
    /// it can make more than its input has.
    Switching { volts: f64, loss: Loss, is_up: bool },
    /// Input, battery, ground. Fills the battery with this current, if it is allowed to.
    Charger { amps: f64 },
    /// Plus, minus, output, both supplies.
    Amplifier,
    /// Plus, minus, output, both supplies. The output of most only pulls down.
    Comparator { is_open: bool },
    /// K, A, and what the voltage is measured at: against A, or against K if `is_upper`. Takes as much
    /// as it needs to hold this voltage, but only above `least` between K and A.
    Shunt { volts: f64, least: f64, is_upper: bool },
    /// Plus, minus. `ohms`: what is inside of it, with its cable.
    Source { volts: f64, ohms: f64 },
}

#[derive(Clone, PartialEq, Debug)]
pub struct Element {
    /// By its place in [`ecad_roles::Roles::parts`].
    pub part: u32,
    pub does: Does,
    pub ends: Vec<End>,
}

/// The current into an end is the sum of those into terminals of what stands for the element.
pub(crate) type Terminals = Vec<(String, usize)>;

/// The resistance of the output of a regulator, in ohms.
const HOLDS: f64 = 0.001;
/// How strongly a regulator acts on what is missing behind its coil.
const LOOKS: f64 = 100.0;

/// How much more a shunt takes for a volt too much, in amperes. That is 0.2 ohms, as a TL431 has.
const SHUNT: f64 = 5.0;

impl Element {
    /// Writes the element for the simulator, at the nodes `n`. `i` tells it from the others. Gives the terminals
    /// whose currents flow into each of its ends.
    pub(crate) fn write(
        &self,
        i: usize,
        is_most: bool,
        is_charging: bool,
        n: &[String],
        out: &mut String,
    ) -> Vec<Terminals> {
        let at = |device: &str, terminal: usize| vec![(format!("{device}{i}"), terminal)];
        let two = |device: &str| vec![at(device, 0), at(device, 1)];
        match self.does {
            Does::Resistor { ohms } | Does::Switch { ohms } => {
                let _ = writeln!(out, "R{i} {} {} {ohms:e}", n[0], n[1]);
                two("r")
            }
            Does::Capacitor { farads } => {
                let _ = writeln!(out, "C{i} {} {} {farads:e}", n[0], n[1]);
                two("c")
            }
            Does::Coil { henries, ohms } => {
                let _ =
                    writeln!(out, "L{i} {} x{i} {henries:e}\nR{i} x{i} {} {ohms:e}", n[0], n[1]);
                vec![at("l", 0), at("r", 1)]
            }
            // A curve as steep as that of a real diode would be hard to solve.
            Does::Diode(Curve::Ideal) => {
                let _ = writeln!(
                    out,
                    "B{i} {a} {b} I=10*(v({a},{b})+sqrt(v({a},{b})*v({a},{b})+1e-8))",
                    a = n[0],
                    b = n[1]
                );
                two("b")
            }
            Does::Diode(curve) => {
                let _ = writeln!(
                    out,
                    "D{i} {} {} md{i}\n.model md{i} D({})",
                    n[0],
                    n[1],
                    curve.model()
                );
                two("d")
            }
            Does::Bipolar { is_npn } => {
                let kind = if is_npn { "NPN" } else { "PNP" };
                let _ = writeln!(
                    out,
                    "Q{i} {} {} {} mq{i}\n.model mq{i} {kind}(Is=1e-14 Bf=200 Vaf=100 Rb=10 Rc=0.2)",
                    n[0], n[1], n[2]
                );
                vec![at("q", 0), at("q", 1), at("q", 2)]
            }
            Does::Field { is_n, starts, ohms } => {
                // Most of the resistance is in the drain, the rest in the channel at 5 V.
                let (sign, kind) = if is_n { ("", "") } else { ("-", "pchan ") };
                let gain = 2.0 / ohms;
                let _ = writeln!(
                    out,
                    "M{i} {} {} {} mm{i}\n.model mm{i} VDMOS({kind}Vto={sign}{starts} Kp={gain:e} \
                     Rd={:e} Is=1e-12)",
                    n[0],
                    n[1],
                    n[2],
                    ohms / 2.0
                );
                vec![at("m", 0), at("m", 1), at("m", 2)]
            }
            Does::Load { normal, most, volts } => {
                let amps = if is_most { most } else { normal };
                let _ = writeln!(
                    out,
                    "B{i} {a} {b} I={amps:e}*tanh(3*v({a},{b})/{volts})",
                    a = n[0],
                    b = n[1]
                );
                two("b")
            }
            Does::Linear { volts, drop, ohms } => {
                // One for a negative voltage is the same, seen from the other side.
                let [input, output, g, _] = n else { return Vec::new() };
                let (sign, over) = if volts < 0.0 {
                    ("-", format!("v({g},{input})"))
                } else {
                    ("", format!("v({input},{g})"))
                };
                let _ = writeln!(
                    out,
                    "B{i} x{i} {g} V={sign}max(0,min({:e},{over}-{drop}-{ohms:e}*{sign}i(V{i})))\n\
                     R{i} x{i} y{i} {HOLDS}\nV{i} y{i} {output} 0\n\
                     Bi{i} {input} {g} I={sign}max(0,{sign}i(V{i}))",
                    volts.abs()
                );
                vec![at("bi", 0), at("v", 1), Vec::new(), Vec::new()]
            }
            Does::Switching { volts, loss, is_up } => {
                let Loss { efficiency, ohms, idle, most, follows, holds } = loss;
                let [input, output, g, sense, ..] = n else { return Vec::new() };
                let back = n.get(4).unwrap_or(g);
                // It looks at the voltage behind its coil, and makes a bit more to get that right.
                let set = match input == sense || output == sense {
                    true => format!("{volts:e}"),
                    false => format!("({volts:e}+{LOOKS}*({volts:e}-v({sense},{g})))"),
                };
                let made = match is_up || volts < 0.0 {
                    _ if let Some(usual) = follows => {
                        format!("{volts:e}/{usual}*max(0,v({input},{back}))")
                    }
                    // Works from about a volt on.
                    true => format!("{set}*(0.5+0.5*tanh(5*(v({input},{back})-1)))"),
                    false => format!("min({set},{most}*v({input},{g}))"),
                };
                let mut ends = vec![at("bi", 0), at("v", 1), Vec::new(), Vec::new()];
                ends.resize(n.len(), Vec::new());
                let _ = writeln!(
                    out,
                    "B{i} x{i} {g} V={made}\nR{i} x{i} y{i} {:e}\nV{i} y{i} {output} 0\n\
                     Bi{i} {input} {back} I=(max(0,v({output},{g})*i(V{i}))/{efficiency}+{ohms:e}*i(V{i})^2)/max(0.5,v({input},{back}))+{idle:e}*tanh(v({input},{back}))",
                    HOLDS + holds
                );
                ends
            }
            Does::Charger { amps } => {
                if !is_charging {
                    return vec![Vec::new(); 3];
                }
                // Less when the battery is nearly full, or its supply is too low.
                let _ = writeln!(
                    out,
                    "B{i} {a} {b} I={amps:e}*max(0,tanh(10*v({a},{b})))*max(0,tanh(20*({FULL}-v({b},{g}))))",
                    a = n[0],
                    b = n[1],
                    g = n[2]
                );
                vec![at("b", 0), at("b", 1), Vec::new()]
            }
            Does::Amplifier | Does::Comparator { is_open: false } => {
                let [plus, minus, output, high, low] = n else { return Vec::new() };
                let _ = writeln!(
                    out,
                    "B{i} x{i} 0 V=(v({high})+v({low}))/2+0.49*v({high},{low})*tanh(1e4*v({plus},{minus}))\n\
                     V{i} x{i} y{i} 0\nR{i} y{i} {output} 50\n\
                     Bh{i} {high} 0 I=max(0,i(V{i}))\nBl{i} 0 {low} I=max(0,-i(V{i}))"
                );
                vec![Vec::new(), Vec::new(), at("r", 1), at("bh", 0), at("bl", 1)]
            }
            Does::Comparator { is_open: true } => {
                let [plus, minus, output, _, low] = n else { return Vec::new() };
                let _ = writeln!(
                    out,
                    "B{i} {output} {low} I=v({output},{low})/40*(1+tanh(1e4*v({minus},{plus})))"
                );
                vec![Vec::new(), Vec::new(), at("b", 0), Vec::new(), at("b", 1)]
            }
            Does::Shunt { volts, least, is_upper } => {
                let [k, a, r] = n else { return Vec::new() };
                let seen = if is_upper { format!("v({k},{r})") } else { format!("v({r},{a})") };
                // Turned around, it is a diode.
                let _ = writeln!(
                    out,
                    "B{i} {k} {a} I=min({SHUNT}*max(0,{seen}-{volts:e}),max(0,v({k},{a})-{least})/2)\
                     -max(0,v({a},{k})-0.6)"
                );
                vec![at("b", 0), at("b", 1), Vec::new()]
            }
            Does::Source { volts, ohms } => {
                let _ = writeln!(out, "V{i} x{i} {} {volts:e}\nR{i} {} x{i} {ohms}", n[1], n[0]);
                vec![at("r", 0), at("v", 1)]
            }
        }
    }
}

impl Curve {
    fn model(self) -> String {
        match self {
            Curve::Silicon => "Is=4e-9 N=1.8 Rs=0.05".to_owned(),
            Curve::Schottky => "Is=1e-6 N=1.05 Rs=0.05".to_owned(),
            // Written as a formula instead.
            Curve::Ideal => String::new(),
            Curve::Light(volts) => {
                // Two times the voltage of heat, and 5 ohms.
                let start = 0.01 / ((volts - 0.05) / 0.0517).exp();
                format!("Is={start:e} N=2 Rs=5")
            }
            Curve::Zener(volts) => format!("Is=4e-9 N=1.8 Rs=1 Bv={volts} Ibv=5e-3"),
        }
    }
}
