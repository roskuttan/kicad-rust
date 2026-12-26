//! How wide the tracks of fast signals have to be, and why.

use ecad_advice::{Advisor, Fit};
use ecad_board::{Board, Layer, NetId};
use ecad_geom::{MM, Nm};
use ecad_intent::{Bus, Ohms, Source};
use ecad_roles::NetKind;
use ecad_rules::{Rules, Size};
use ecad_stackup::fields;
use std::collections::BTreeMap;

/// The edges of slower signals do not see the impedance of a track that fits on a board, in
/// picoseconds. Ethernet has slower ones, but its cable goes on for a hundred metres.
const SLOWEST: f64 = 1500.0;

/// What all makers of boards can do without asking more for it: tracks and gaps on boards of two
/// layers, and on those with more. JLCPCB and PCBWay both go down to 0.09 mm with four layers.
const TWO_LAYERS: Smallest = Smallest { width: 127_000, gap: 127_000 };
const MORE_LAYERS: Smallest = Smallest { width: 100_000, gap: 100_000 };

/// The smallest track and gap that may be used.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Smallest {
    pub width: Nm,
    pub gap: Nm,
}

impl Smallest {
    pub(crate) fn of(board: &Board) -> Smallest {
        let layers = board.layers.iter().filter(|l| l.layer.is_copper()).count();
        if layers > 2 { MORE_LAYERS } else { TWO_LAYERS }
    }
}

/// Nets that get tracks of the same impedance.
#[derive(Clone, PartialEq, Debug)]
pub struct Class {
    /// Of the net class and of its tuning profile, such as `DDR4 45 ohm`.
    pub name: String,
    pub bus: Bus,
    pub is_pair: bool,
    /// What the signal wants, between the lines for a pair.
    pub wanted: Ohms,
    pub nets: Vec<NetId>,
    /// For each layer with tracks.
    pub lines: Vec<Line>,
    /// Less room to other copper than usual, where a chip has its pins closer together.
    pub clearance: Option<Nm>,
}

/// The tracks of a class on one layer.
#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub layer: Layer,
    /// `None` if no usual track has the impedance there.
    pub fit: Option<Fit>,
    /// The room to leave to other lines outside of the chips, where neighbours matter much.
    pub room: Option<Nm>,
}

impl Class {
    /// What to take where only one size can be told: that on the outside, or on the first layer
    /// that has one.
    pub fn usual(&self) -> Option<&Fit> {
        self.lines.iter().find_map(|l| l.fit.as_ref())
    }

    /// The layers where it cannot have its impedance, if there are others where it can.
    pub fn bad_layers(&self) -> impl Iterator<Item = Layer> {
        let has_good = self.usual().is_some();
        self.lines.iter().filter(move |l| has_good && l.fit.is_none()).map(|l| l.layer)
    }

    /// Why its tracks have that impedance.
    pub fn why(&self) -> String {
        let Ohms { ohms, from, to } = self.wanted;
        let between = if self.is_pair { " between the two lines" } else { "" };
        let who = match self.bus {
            Bus::Memory(_) => "suits the chips of all makers",
            Bus::Radio => "is what antennas and radio chips are made for",
            _ => "is what the standard or chip makers ask for",
        };
        let name = self.bus.needs().name;
        let room = self.bus.room().map(|r| {
            format!(". Outside of the chips, leave {r} times the height above the plane to other lines, or they can shut its eye")
        });
        format!("{name}: {ohms} Ω{between} {who}; {from:.0} to {to:.0} Ω still works{}", room.unwrap_or_default())
    }
}

impl Line {
    /// Why its tracks are that wide. `name` gives the names of layers.
    pub fn why(&self, height: impl Fn(Layer) -> Option<f64>, name: impl Fn(Layer) -> String) -> String {
        let Some(fit) = &self.fit else {
            return "no usual track has the impedance here: the next plane is too far away".to_owned();
        };
        let over = fit.over.and_then(|l| Some(format!(", as {} is {:.3} mm away", name(l), height(l)?)));
        let room = self.room.map(|r| format!("; leave {:.2} mm beside them", f64::from(r) / f64::from(MM)));
        format!("{} gives {:.1} Ω{}{}", fit.size(), fit.ohms, over.unwrap_or_default(), room.unwrap_or_default())
    }
}

/// Finds the classes, the nets that somebody chose a class for, and the smallest sizes if those of
/// the board are too large.
pub(crate) fn classes(
    board: &Board,
    rules: &Rules,
    advisor: &Advisor,
    is_free: &dyn Fn(NetId) -> bool,
) -> (Vec<Class>, Vec<NetId>, Option<Smallest>) {
    let mut layers: Vec<Layer> = board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
    layers.sort_by_key(|l| l.copper_depth());
    let smallest = Smallest::of(board);

    let mut kept = Vec::new();
    let mut sorted: BTreeMap<(Bus, bool, u32), Vec<NetId>> = BTreeMap::new();
    for (i, net) in advisor.intent.nets.iter().enumerate() {
        let id = NetId(i as u32);
        let is_quick = net.bus.needs().edge <= SLOWEST || net.bus == Bus::Ethernet;
        let Some(wanted) = net.ohms.as_ref().filter(|_| net.kind == NetKind::Signal && is_quick) else {
            continue;
        };
        // What a class asks for by its name is what somebody chose, or what we wrote there.
        let needs = net.bus.needs();
        let own = if net.partner.is_some() { needs.pair } else { needs.single };
        let wanted = if matches!(wanted.source, Source::Class(_)) && is_free(id) { own } else { Some(wanted.ohms) };
        let Some(wanted) = wanted else { continue };
        if !is_free(id) {
            kept.push(id);
            continue;
        }
        sorted.entry((net.bus, net.partner.is_some(), wanted.ohms.round() as u32)).or_default().push(id);
    }

    // Chips with their pins in a field have little room between them.
    let tight = fields(board, &advisor.roles);
    let at_field = |net: NetId| {
        let pads = &advisor.roles.nets[net.0 as usize].pads;
        pads.iter().any(|p| tight.iter().any(|f| f.reference == advisor.roles.part(*p).reference))
    };
    // Not that of the class of a net, which may be what an earlier plan gave it.
    let usual = rules.settings.net_classes.default.get(Size::Clearance).unwrap_or(0);
    let mut out = Vec::new();
    for ((bus, is_pair, ohms), nets) in sorted {
        let needs = bus.needs();
        let Some(wanted) = (if is_pair { needs.pair } else { needs.single }) else { continue };
        let lines = layers.iter().filter(|&&l| advisor.has_tracks(l)).map(|&layer| {
            let fit = advisor.fit(nets[0], layer, wanted.ohms, [smallest.width, smallest.gap]);
            let height = fit.as_ref().and_then(|f| advisor.lines.stack.distance(layer, f.over?));
            let room = bus.room().zip(height).map(|(r, h)| (r * h * f64::from(MM)).round() as Nm);
            Line { layer, fit, room }
        });
        let is_tight = usual > smallest.gap && nets.iter().any(|&n| at_field(n));
        out.push(Class {
            name: format!("{} {ohms} ohm{}", needs.name, if is_pair { " pair" } else { "" }),
            bus,
            is_pair,
            wanted,
            lines: lines.collect(),
            clearance: is_tight.then_some(smallest.gap),
            nets,
        });
    }
    // One that no layer is good for says nothing.
    out.retain(|c| c.usual().is_some());

    let setup = &rules.settings.setup;
    let fits = || out.iter().flat_map(|c| &c.lines).filter_map(|l| l.fit.as_ref());
    let is_too_large = fits().any(|f| f.width < setup.track_width || f.gap.is_some_and(|g| g < setup.clearance))
        || out.iter().any(|c| c.clearance.is_some_and(|c| c < setup.clearance));
    (out, kept, is_too_large.then_some(smallest))
}
