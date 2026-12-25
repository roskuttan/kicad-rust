//! Design rules and net classes, which come after the blocks.

use super::blocks::letters;
use crate::xml::Node;

const RULES: [u8; 4] = [0x10, 0x04, 0x00, 0x20];
const CLASS: [u8; 4] = [0x25, 0x04, 0x00, 0x20];
/// Where the numbers begin.
const RULES_START: [u8; 4] = 0x1234_5678_u32.to_le_bytes();
const CLASS_START: [u8; 4] = 0x8765_4321_u32.to_le_bytes();

fn text_end(data: &[u8]) -> usize {
    data.iter().position(|b| *b == 0).unwrap_or(data.len())
}

/// A section: its marks, its length and its content.
fn section<'a>(data: &'a [u8], mark: &[u8; 4]) -> Option<(&'a [u8], &'a [u8])> {
    let at = data.windows(4).position(|w| w == mark)?;
    let (length, rest) = data[at + 4..].split_first_chunk::<4>()?;
    let length = u32::from_le_bytes(*length) as usize;
    (length <= rest.len()).then(|| rest.split_at(length))
}

fn after<'a>(data: &'a [u8], mark: &[u8; 4]) -> Option<&'a [u8]> {
    Some(&data[data.windows(4).position(|w| w == mark)? + 4..])
}

struct Numbers<'a>(&'a [u8]);

impl Numbers<'_> {
    fn int(&self, at: usize) -> Option<i32> {
        Some(i32::from_le_bytes(self.0.get(at..at + 4)?.try_into().ok()?))
    }

    fn double(&self, at: usize) -> Option<f64> {
        let v = f64::from_le_bytes(self.0.get(at..at + 8)?.try_into().ok()?);
        (v.is_finite() && v.abs() < 1e6).then_some(v)
    }
}

/// Lengths by their places.
const LENGTHS: &[(usize, &str)] = &[
    (0, "mdWireWire"),
    (4, "mdWirePad"),
    (8, "mdWireVia"),
    (12, "mdPadPad"),
    (16, "mdPadVia"),
    (20, "mdViaVia"),
    (24, "mdSmdPad"),
    (28, "mdSmdVia"),
    (32, "mdSmdSmd"),
    (36, "mdViaViaSameLayer"),
    (44, "mdCopperDimension"),
    (52, "mdDrill"),
    (64, "msWidth"),
    (68, "msDrill"),
    (72, "msMicroVia"),
    (140, "rlMinPadTop"),
    (144, "rlMaxPadTop"),
    (148, "rlMinPadInner"),
    (152, "rlMaxPadInner"),
    (156, "rlMinPadBottom"),
    (160, "rlMaxPadBottom"),
    (164, "rlMinViaOuter"),
    (168, "rlMaxViaOuter"),
    (172, "rlMinViaInner"),
    (176, "rlMaxViaInner"),
    (224, "mlMinStopFrame"),
    (228, "mlMaxStopFrame"),
    (232, "mlMinCreamFrame"),
    (236, "mlMaxCreamFrame"),
    (240, "mlViaStopLimit"),
    (252, "srMinRoundness"),
    (256, "srMaxRoundness"),
    (280, "slThermalIsolate"),
];

const PARTS: &[(usize, &str)] = &[
    (84, "rvPadTop"),
    (92, "rvPadInner"),
    (100, "rvPadBottom"),
    (108, "rvViaOuter"),
    (116, "rvViaInner"),
    (208, "mvStopFrame"),
    (216, "mvCreamFrame"),
    (244, "srRoundness"),
];

/// The design rules of a board, if the file has them.
pub fn design_rules(data: &[u8]) -> Option<Node> {
    let (own, _) = section(data, &RULES)?;
    let mut rest = own;
    let mut texts = Vec::new();
    for _ in 0..3 {
        let end = text_end(rest);
        texts.push(letters(&rest[..end]));
        rest = rest.get(end + 1..)?;
    }
    let numbers = Numbers(after(rest, &RULES_START)?);
    let mut node = Node::new("designrules").with("name", &texts[0]);
    let mut add = |name: &str, value: String| {
        node.children.push(Node::new("param").with("name", name).with("value", value));
    };
    add("layerSetup", texts[2].clone());
    let mm = |v: i32| format!("{}mm", v as f64 / 1e4);
    for (at, name) in LENGTHS {
        if let Some(v) = numbers.int(*at) {
            add(name, mm(v));
        }
    }
    for (at, name) in PARTS {
        if let Some(v) = numbers.double(*at) {
            add(name, v.to_string());
        }
    }
    for (at, name) in [(196, "psTop"), (200, "psBottom"), (204, "psFirst")] {
        if let Some(v) = numbers.int(at) {
            add(name, v.to_string());
        }
    }
    let bytes = [
        (286, "slThermalsForVias"),
        (295, "useDiameter"),
        (296, "psElongationLong"),
        (297, "psElongationOffset"),
    ];
    for (at, name) in bytes {
        if let Some(v) = numbers.0.get(at) {
            add(name, v.to_string());
        }
    }
    for (name, at, count) in [("mtCopper", 298, 16), ("mtIsolate", 362, 15)] {
        let all: Option<Vec<String>> =
            (0..count).map(|i| numbers.int(at + 4 * i).map(mm)).collect();
        if let Some(all) = all {
            add(name, all.join(" "));
        }
    }
    Some(node)
}

/// The net classes, if the file has them.
pub fn classes(data: &[u8]) -> Node {
    let mut node = Node::new("classes");
    let mut rest = data;
    while let Some((own, after_it)) = section(rest, &CLASS) {
        rest = after_it;
        let name = letters(&own[..text_end(own)]);
        let number = own.get(text_end(own) + 1..).and_then(|r| Numbers(r).int(0));
        let (Some(number), Some(values)) = (number, after(own, &CLASS_START)) else { continue };
        let values = Numbers(values);
        let mm = |i: usize| values.int(4 * i).map(|v| v as f64 / 1e4);
        let distances: Vec<(usize, f64)> =
            (0..8).filter_map(|i| Some((i, mm(2 + i)?))).filter(|(_, v)| *v != 0.0).collect();
        let (width, drill) = (mm(0).unwrap_or(0.0), mm(1).unwrap_or(0.0));
        // All eight are always there, also those that nobody made.
        if number != 0 && name.is_empty() && width == 0.0 && drill == 0.0 && distances.is_empty() {
            continue;
        }
        let mut class = Node::new("class")
            .with("number", number)
            .with("name", name)
            .with("width", width)
            .with("drill", drill);
        for (other, v) in distances {
            class.children.push(Node::new("clearance").with("class", other).with("value", v));
        }
        node.children.push(class);
    }
    node
}
