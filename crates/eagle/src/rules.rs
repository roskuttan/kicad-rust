//! The design rules of a board, which also say how large pads and openings are.

use crate::layers::{Layers, number};
use crate::values::with_unit;
use crate::xml::Node;
use ecad_geom::Nm;
use ecad_import::board::{Layer, StackKind, StackLayer};
use std::collections::HashMap;

/// A size that is a part of another one, with its limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Share {
    pub part: f64,
    pub min: Nm,
    pub max: Nm,
}

impl Share {
    const fn mils(part: f64, min: i32, max: i32) -> Share {
        Share { part, min: min * 25_400, max: max * 25_400 }
    }

    pub fn of(self, size: Nm) -> Nm {
        ((size as f64 * self.part).round() as Nm).min(self.max).max(self.min)
    }

    /// The size if it is the same for everything.
    pub fn fixed(self) -> Option<Nm> {
        (self.part == 0.0 || self.min >= self.max).then_some(self.min)
    }
}

/// The least distances between two kinds of copper.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Distances {
    pub wire_wire: Nm,
    pub wire_pad: Nm,
    pub wire_via: Nm,
    pub pad_pad: Nm,
    pub pad_via: Nm,
    pub via_via: Nm,
    pub smd_pad: Nm,
    pub smd_via: Nm,
    pub smd_smd: Nm,
}

#[derive(Clone, Debug)]
pub struct DesignRules {
    /// Numbers of the copper layers.
    pub layer_setup: Vec<u32>,
    /// The way layers are glued together, such as `(1+2*15+16)`.
    setup: String,
    copper: Vec<Nm>,
    isolation: Vec<Nm>,
    pub distances: Distances,
    pub edge: Nm,
    pub holes: Nm,
    pub track_width: Option<Nm>,
    pub hole: Option<Nm>,
    pub micro_hole: Option<Nm>,
    /// Rings around the holes of pads: top, inner, bottom.
    pub pad_ring: [Share; 3],
    /// The same for vias: outside and inside.
    pub via_ring: [Share; 2],
    /// Which rings follow the size that a pad or via was given.
    pub use_diameter: i64,
    /// Shapes of pads on the top, the bottom and of first ones: -1 as they are.
    pub shapes: [i64; 3],
    pub elongation: f64,
    pub offset_elongation: f64,
    pub mask: Share,
    pub paste: Share,
    /// Vias with holes up to this size are under the solder mask.
    pub covered_vias: Nm,
    pub roundness: Share,
    pub thermal_gap: Nm,
    pub thermals_for_vias: bool,
}

impl Default for DesignRules {
    /// What a new board has.
    fn default() -> DesignRules {
        let ring = Share::mils(0.25, 10, 20);
        let via_ring = Share::mils(0.25, 8, 20);
        DesignRules {
            layer_setup: vec![number::TOP, number::BOTTOM],
            setup: "(1*16)".to_owned(),
            copper: Vec::new(),
            isolation: Vec::new(),
            distances: Distances::default(),
            edge: 0,
            holes: 0,
            track_width: None,
            hole: None,
            micro_hole: None,
            pad_ring: [ring; 3],
            via_ring: [via_ring; 2],
            use_diameter: 13,
            shapes: [-1; 3],
            elongation: 1.0,
            offset_elongation: 1.0,
            mask: Share::mils(1.0, 4, 4),
            paste: Share::mils(0.0, 0, 0),
            covered_vias: 0,
            roundness: Share::mils(0.0, 0, 0),
            thermal_gap: 254_000,
            thermals_for_vias: false,
        }
    }
}

impl DesignRules {
    /// Rules of a library, which has none: rings as the usual ones, everything else as it is.
    pub fn read(board: Option<&Node>) -> DesignRules {
        let mut r = DesignRules::default();
        let Some(node) = board.and_then(|b| b.child("designrules")) else { return r };
        let all: HashMap<&str, &str> =
            node.all("param").map(|p| (p.str("name"), p.str("value"))).collect();
        let number = |k: &str| all.get(k)?.trim().parse::<f64>().ok().filter(|v| v.is_finite());
        let length = |k: &str| all.get(k).and_then(|v| with_unit(v));
        let share = |old: Share, part: &str, limits: &str| Share {
            part: number(part).unwrap_or(old.part),
            min: length(&limits.replace('#', "Min")).unwrap_or(old.min),
            max: length(&limits.replace('#', "Max")).unwrap_or(old.max),
        };
        let lengths = |k: &str| -> Vec<Nm> {
            let all = all.get(k).copied().unwrap_or_default();
            all.split_whitespace().filter_map(with_unit).collect()
        };
        if let Some(setup) = all.get("layerSetup") {
            let numbers = setup.split(|c: char| !c.is_ascii_digit());
            let numbers = numbers.filter_map(|n| n.parse().ok());
            r.layer_setup = numbers.filter(|n| (1..=number::BOTTOM).contains(n)).collect();
            r.setup = (*setup).to_owned();
        }
        (r.copper, r.isolation) = (lengths("mtCopper"), lengths("mtIsolate"));
        let distance = |k: &str| length(k).unwrap_or(0).max(0);
        r.distances = Distances {
            wire_wire: distance("mdWireWire"),
            wire_pad: distance("mdWirePad"),
            wire_via: distance("mdWireVia"),
            pad_pad: distance("mdPadPad"),
            pad_via: distance("mdPadVia"),
            via_via: distance("mdViaVia"),
            smd_pad: distance("mdSmdPad"),
            smd_via: distance("mdSmdVia"),
            smd_smd: distance("mdSmdSmd"),
        };
        (r.edge, r.holes) = (distance("mdCopperDimension"), distance("mdDrill"));
        (r.track_width, r.hole) = (length("msWidth"), length("msDrill"));
        // The largest size stands for "none allowed".
        r.micro_hole = length("msMicroVia").filter(|v| *v < 9_900_000);
        for (ring, side) in r.pad_ring.iter_mut().zip(["Top", "Inner", "Bottom"]) {
            *ring = share(*ring, &format!("rvPad{side}"), &format!("rl#Pad{side}"));
        }
        for (ring, side) in r.via_ring.iter_mut().zip(["Outer", "Inner"]) {
            *ring = share(*ring, &format!("rvVia{side}"), &format!("rl#Via{side}"));
        }
        r.use_diameter = number("useDiameter").map_or(r.use_diameter, |v| v as i64);
        for (shape, key) in r.shapes.iter_mut().zip(["psTop", "psBottom", "psFirst"]) {
            *shape = number(key).map_or(-1, |v| v as i64);
        }
        r.elongation = number("psElongationLong").map_or(1.0, |v| v / 100.0);
        r.offset_elongation = number("psElongationOffset").map_or(1.0, |v| v / 100.0);
        r.mask = share(r.mask, "mvStopFrame", "ml#StopFrame");
        r.paste = share(r.paste, "mvCreamFrame", "ml#CreamFrame");
        r.covered_vias = length("mlViaStopLimit").unwrap_or(0);
        r.roundness = share(r.roundness, "srRoundness", "sr#Roundness");
        r.thermal_gap = length("slThermalIsolate").unwrap_or(r.thermal_gap);
        r.thermals_for_vias = number("slThermalsForVias") == Some(1.0);
        r
    }

    /// How the board is built, if the file says so.
    pub fn stackup(&self, layers: &Layers) -> Vec<StackLayer> {
        let count = layers.copper.len();
        if self.copper.is_empty() || self.isolation.is_empty() || count != layers.copper_count() {
            return Vec::new();
        }
        let at = |all: &[Nm], number: u32, usual: Nm| {
            all.get(number as usize - 1).copied().filter(|v| *v > 0).unwrap_or(usual)
        };
        let outer = |layer: Layer, thickness: Nm| StackLayer {
            thickness,
            ..StackLayer { kind: StackKind::Outer(layer), ..StackLayer::empty() }
        };
        let mut all =
            vec![outer(Layer::F_SILK, 0), outer(Layer::F_PASTE, 0), outer(Layer::F_MASK, 10_000)];
        for (i, number) in layers.copper.iter().enumerate() {
            let Some(layer) = layers.get(*number) else { continue };
            let thickness = at(&self.copper, *number, 35_000);
            let kind = StackKind::Copper(layer);
            all.push(StackLayer { kind, thickness, ..StackLayer::empty() });
            if i + 1 < count {
                all.push(StackLayer {
                    kind: if self.is_core(*number) { StackKind::Core } else { StackKind::Prepreg },
                    thickness: at(&self.isolation, *number, 200_000),
                    material: "FR4".to_owned(),
                    epsilon: Some(4.5),
                    loss: Some(0.02),
                    ..StackLayer::empty()
                });
            }
        }
        all.extend([
            outer(Layer::B_MASK, 10_000),
            outer(Layer::B_PASTE, 0),
            outer(Layer::B_SILK, 0),
        ]);
        all
    }

    /// Whether a layer lies on a core, and not on glue, towards the next one.
    fn is_core(&self, number: u32) -> bool {
        let mut last = 0;
        let mut digits = String::new();
        for c in self.setup.chars() {
            if c.is_ascii_digit() {
                digits.push(c);
                continue;
            }
            if !digits.is_empty() {
                last = digits.parse().unwrap_or(0);
                digits.clear();
            }
            if last == number && matches!(c, '*' | '+') {
                return c == '*';
            }
        }
        true
    }
}
