//! Mistakes that look fine on the page: lines of an interface that are swapped, a bus that nothing
//! pulls up, and levels that are too high for a chip.

use super::names::{Bus, Line, roles};
use super::{Port, Side, opposite, pins, settled_line, volts, word};
use crate::view::{Kind, View};
use ecad_finding::{Finding, Involved, Severity};
use ecad_roles::NetKind;
use ecad_schematic::{Design, Nets, PinKind};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Slip {
    /// TX on TX, or SDA on SCL.
    Swapped,
    /// Nothing pulls the lines of an I2C bus up.
    NoPullUp,
    /// More volts than the chip runs on.
    TooHigh,
}

impl Slip {
    pub const ALL: [Slip; 3] = [Slip::Swapped, Slip::NoPullUp, Slip::TooHigh];

    pub fn key(self) -> &'static str {
        match self {
            Slip::Swapped => "swapped_lines",
            Slip::NoPullUp => "missing_pull_up",
            Slip::TooHigh => "level_too_high",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Slip::Swapped => "Lines of an interface are swapped",
            Slip::NoPullUp => "I2C line without a pull-up resistor",
            Slip::TooHigh => "Signal with a higher voltage than the chip runs on",
        }
    }

    /// What to do about it.
    pub fn remedy(self) -> &'static str {
        match self {
            Slip::Swapped => "Exchange the two wires at one of the chips.",
            Slip::NoPullUp => {
                "Chips only pull these lines down. Put one resistor from each line to the supply, \
                 4.7k is usual."
            }
            Slip::TooHigh => {
                "Look up in the datasheet whether the pin takes this voltage. If not, put a level \
                 shifter or a divider in between."
            }
        }
    }
}

/// Whether two pins on one net fit each other: nothing if their names do not tell.
fn fits(a: &Side, p: &Port, b: &Side, q: &Port) -> Option<Result<(), (Bus, Line, Line)>> {
    let crossed = a.listens == b.listens;
    let both_led = a.is_led && b.is_led;
    let leads = a.rank > b.rank;
    let mut wrong = None;
    for r in &p.roles {
        for s in q.roles.iter().filter(|s| s.bus == r.bus) {
            let bus = r.bus;
            let is_data = |l: Line| matches!(l, Line::In | Line::Out);
            let sides = [r.line, s.line];
            // Any pin can select a chip, and a plug can be named from either side.
            if sides.contains(&Line::Select)
                || (a.is_plug() && b.is_plug())
                || (bus == Bus::Uart && (a.is_plug() || b.is_plug()))
                || (sides.iter().any(|l| is_data(*l)) && (a.is_plug() || b.is_plug()))
                || (sides.iter().all(|l| is_data(*l)) && both_led)
                || (r.line == s.line && !a.rank.0 && !b.rank.0 && bus == Bus::Spi)
            {
                return Some(Ok(()));
            }
            let own = settled_line(bus, r.line, leads && !both_led);
            let other = settled_line(bus, s.line, !leads && !both_led);
            let mate = opposite(bus, other, crossed);
            let is_sound =
                bus == Bus::I2s && sides.contains(&Line::Data) && sides.iter().any(|l| is_data(*l));
            if own == mate || is_sound {
                return Some(Ok(()));
            }
            wrong.get_or_insert((bus, r.line, s.line));
        }
    }
    wrong.map(Err)
}

fn involved(design: &Design, p: &Port) -> Involved {
    let part = &design.parts[p.end.part];
    let node = design.symbol(part).node;
    let doc = &design.page(part.sheet).doc;
    let uuid = doc.find(node, "uuid").and_then(|u| doc.arg(u, 0)).map(|a| doc.text(a).into_owned());
    Involved {
        node,
        uuid: uuid.unwrap_or_default(),
        sheet: Some(part.sheet),
        at: p.at,
        name: format!("{} pin {} {}", p.end.reference, p.end.number, p.end.name),
    }
}

fn finding(design: &Design, kind: Slip, message: String, ports: &[&Port]) -> Finding<Slip> {
    let mut f = Finding::new(kind, Severity::Warning, message, ports[0].at);
    f.sheet = Some(ports[0].sheet);
    f.items = ports.iter().take(4).map(|p| involved(design, p)).collect();
    f
}

/// Looks at everything that is connected so far.
pub fn slips(design: &Design, nets: &Nets) -> Vec<Finding<Slip>> {
    let view = View::of(design, nets);
    let on = pins(nets);
    let sides: Vec<Side> =
        view.chips.iter().map(|c| Side::new(design, nets, &view, &on, c)).collect();
    let supply: Vec<Option<f64>> = sides.iter().map(|s| volts(nets, s)).collect();
    let mut by_net: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
    for (s, side) in sides.iter().enumerate() {
        for (i, p) in side.ports.iter().enumerate() {
            if let Some(n) = p.net.filter(|n| view.kinds[*n] == NetKind::Signal) {
                by_net.entry(n).or_default().push((s, i));
            }
        }
    }
    // What each net reaches through one resistor.
    let mut past: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for s in view.supports.iter().filter(|s| s.kind == Kind::Resistor) {
        past.entry(s.nets[0]).or_default().insert(s.nets[1]);
        past.entry(s.nets[1]).or_default().insert(s.nets[0]);
    }
    let mut out = Vec::new();
    for (net, all) in &by_net {
        let port = |k: &(usize, usize)| &sides[k.0].ports[k.1];
        let mut is_told = false;
        for (k, x) in all.iter().enumerate() {
            for y in all[k + 1..].iter().filter(|y| y.0 != x.0) {
                let (p, q) = (port(x), port(y));
                if !is_told
                    && (p.is_named || q.is_named)
                    && !(p.any || q.any)
                    && let Some(Err((bus, r, s))) = fits(&sides[x.0], p, &sides[y.0], q)
                {
                    is_told = true;
                    let say = |p: &Port, line| {
                        let own = word(bus, line);
                        if p.is_named {
                            format!("{} of {}", p.end.name, p.end.reference)
                        } else {
                            format!(
                                "{} of {}, which can only be {own},",
                                p.end.name, p.end.reference
                            )
                        }
                    };
                    let text = format!(
                        "{} is connected to {}. They look swapped for {}",
                        say(p, r),
                        say(q, s).trim_end_matches(','),
                        bus.word()
                    );
                    out.push(finding(design, Slip::Swapped, text, &[p, q]));
                }
                let drives = |p: &Port| p.kind == PinKind::Output;
                for (d, from, t, to) in [(x.0, p, y.0, q), (y.0, q, x.0, p)] {
                    if let (true, PinKind::Input, Some(v), Some(w)) =
                        (drives(from), to.kind, supply[d], supply[t])
                        && v > w * 1.2
                    {
                        let text = format!(
                            "{} of {} sends {v} V to {} of {}, which runs on {w} V",
                            from.end.name, from.end.reference, to.end.name, to.end.reference
                        );
                        out.push(finding(design, Slip::TooHigh, text, &[to, from]));
                    }
                }
            }
        }
        // I2C lines are only ever pulled down by the chips.
        let is_i2c = |k: &&(usize, usize)| port(k).roles.iter().any(|r| r.bus == Bus::I2c);
        let bus: Vec<_> = all.iter().filter(is_i2c).collect();
        let chips: BTreeSet<usize> = bus.iter().map(|k| k.0).collect();
        // `SDA/SDI` can also be a line of SPI, which needs none.
        let sure = bus.iter().any(|k| {
            let p = port(k);
            p.is_named && p.roles.iter().all(|r| r.bus == Bus::I2c)
        });
        let outside =
            all.iter().any(|k| sides[k.0].is_plug() || sides[k.0].chip.reference.starts_with("RN"));
        let near = past.get(net).cloned().unwrap_or_default();
        let further = near.iter().filter_map(|n| past.get(n)).flatten();
        let pulls: Vec<usize> = near
            .iter()
            .chain(further.filter(|n| *n != net))
            .copied()
            .filter(|n| view.kinds[*n] == NetKind::Supply)
            .collect();
        // An engineer who calls it `SPI_MOSI` uses it as that.
        let called = roles(nets.all[*net].name.rsplit(['/', '.']).next().unwrap_or(""));
        let is_other = !called.is_empty() && called.iter().all(|r| r.bus != Bus::I2c);
        if chips.len() < 2 || !sure || is_other {
            continue;
        }
        let first = port(bus.iter().find(|k| port(k).is_named).unwrap_or(&bus[0]));
        if pulls.is_empty() && !outside {
            let name = nets.all[*net].name.rsplit('/').next().unwrap_or("").to_owned();
            let what = if name.contains("-(") || name.is_empty() {
                format!("{} of {}", first.end.name, first.end.reference)
            } else {
                name
            };
            let ports: Vec<&Port> = std::iter::once(first)
                .chain(bus.iter().map(|k| port(k)).filter(|p| p.end != first.end))
                .collect();
            let text = format!("Nothing pulls the I2C line {what} up");
            out.push(finding(design, Slip::NoPullUp, text, &ports));
        }
        let most = pulls.iter().filter_map(|n| ecad_intent::volts(&nets.all[*n].name));
        if let Some(v) = most.max_by(f64::total_cmp) {
            for k in &bus {
                if let Some(w) = supply[k.0].filter(|w| v > w * 1.2) {
                    let p = port(k);
                    let text = format!(
                        "{} of {} is pulled up to {v} V, but the chip runs on {w} V",
                        p.end.name, p.end.reference
                    );
                    out.push(finding(design, Slip::TooHigh, text, &[p]));
                }
            }
        }
    }
    out
}
