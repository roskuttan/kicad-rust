//! Reads designs of Eagle: the files of its version 6 and newer, which are XML, and older ones.

mod binary;
mod board;
mod demands;
mod draw;
mod layers;
mod library;
mod package;
mod rules;
mod sheet;
mod values;
mod xml;

use board::{Classes, Converted};
use ecad_import::board::{Board, Islands};
use ecad_import::schematic::Power;
use ecad_import::{Import, Level, Place, Report, Rules, Schematic, Severity, join};
use layers::Layers;
pub use library::import_library;
use package::{Packages, Table};
use rules::DesignRules;
use std::collections::{BTreeMap, HashMap};
pub use xml::Node;

pub const PROGRAM: &str = "Eagle";

/// What is in a file. `None` if Eagle did not write it.
pub fn drawing(data: &[u8]) -> Option<Node> {
    if let Some(old) = binary::read(data) {
        return Some(old);
    }
    // Its name comes early, so other files are known without reading them all.
    let start: Vec<u8> = data.iter().take(4096).copied().filter(|b| *b != 0).collect();
    if !start.windows(6).any(|w| w == b"<eagle") {
        return None;
    }
    let mut root = Node::parse(data).filter(|n| n.name == "eagle")?;
    let at = root.children.iter().position(|c| c.name == "drawing")?;
    Some(root.children.swap_remove(at))
}

/// Whether the end of a file is missing.
fn is_cut_off(data: &[u8]) -> bool {
    let end: Vec<u8> = data.iter().rev().take(4096).copied().filter(|b| *b != 0).collect();
    data.first() != Some(&binary::START) && !end.windows(8).any(|w| w == b">elgae/<")
}

/// A schematic, a board, or both: `files` gives the content of another file next to this one, and
/// the schematic and the board of a design have the same name. `None` if the file is neither.
pub fn import(name: &str, data: &[u8], files: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<Import> {
    let own = drawing(data)?;
    let is_board = own.child("board").is_some();
    if !is_board && own.child("schematic").is_none() {
        return None;
    }
    let ending = if is_board { "sch" } else { "brd" };
    let other = files(&format!("{name}.{ending}"));
    let wanted = if is_board { "schematic" } else { "board" };
    let twin = other.as_ref().and_then(|d| drawing(d)).filter(|d| d.child(wanted).is_some());
    let (sheets, board) = if is_board { (twin, Some(own)) } else { (Some(own), twin) };

    let mut out = Import { name: name.to_owned(), source: PROGRAM.to_owned(), ..Import::default() };
    if [Some(data), other.as_deref()].into_iter().flatten().any(is_cut_off) {
        let text = "The end of the file is missing, and with it a part of the design";
        out.report.add(Level::Lost, text);
    }
    let mut converted = board.as_ref().and_then(|b| board::convert(b, sheets.as_ref()));
    let mut variables = BTreeMap::new();
    if let Some(sheets) = &sheets {
        variables = add_schematic(&mut out, sheets, converted.as_mut());
    }
    if let Some(c) = converted {
        add_board(&mut out, c, &mut variables);
    }
    for (name, value) in variables {
        if value.is_empty() {
            let text = "Texts name values the design does not have. They can be set in the project's text variables";
            out.report.item(Level::Changed, text, name.as_str());
        }
        let value = if value.is_empty() { format!(">{name}") } else { value };
        out.variables.push((name, value));
    }
    Some(out)
}

/// Adds the schematic, and ties the board to it. Gives the values that texts can name.
fn add_schematic(
    out: &mut Import,
    drawing: &Node,
    board: Option<&mut Converted>,
) -> BTreeMap<String, String> {
    let alone = board.is_none().then(|| packages(drawing, &mut out.report));
    let all = match (&board, &alone) {
        (Some(b), _) => &b.packages,
        (_, Some((_, packages))) => packages,
        _ => return BTreeMap::new(),
    };
    let footprint = |library: &str, urn: &str, package: &str| {
        all.find(library, urn, package).map(|f| format!("{}:{}", f.library, f.name))
    };
    let Some(mut drawn) = sheet::draw(drawing, &footprint) else { return BTreeMap::new() };
    out.report.append(std::mem::take(&mut drawn.report));
    out.schematic = Some(drawn.schematic);
    let mut report = std::mem::take(&mut out.report);
    let classes = sheet::check(out, &drawn.connected, &mut report);
    if let (Some(c), Some(s)) = (board, &out.schematic) {
        match out.circuit() {
            Ok(circuit) => {
                let old = c.board.nets.clone();
                let places = places(s, &c.elements);
                let joined = join(&circuit, s, &mut c.board, &places, &mut report);
                let new = |name: &mut String| {
                    if let Some(i) = old.iter().position(|n| n == name) {
                        name.clone_from(&c.board.nets[joined.nets[i]]);
                    }
                };
                c.classes.all.iter_mut().flat_map(|c| &mut c.nets).for_each(new);
            }
            Err(e) => {
                let text = "The board and the schematic could not be compared";
                report.item(Level::Lost, text, e);
            }
        }
    } else {
        let mut own = Classes::read(drawing.child("schematic").unwrap_or(drawing));
        for (number, class) in &own.numbers {
            own.all[*class].nets.extend(classes.get(number).into_iter().flatten().cloned());
        }
        out.rules = Rules { classes: demands::plain_classes(own), ..Rules::default() };
    }
    let text = "Eagle does not tell pins that give power from those that take it, so the check for power inputs without a supply is off";
    report.add(Level::Info, text);
    out.schematic_severities.push(("power_pin_not_driven".to_owned(), Severity::Ignore));
    out.footprints = alone.map(|(board, _)| board);
    out.report = report;
    drawn.values
}

/// The packages in the libraries of a schematic, with a board that is only there for them.
fn packages(drawing: &Node, report: &mut Report) -> (Board, Packages) {
    let rules = DesignRules::read(None);
    let layers = Layers::read(&[drawing], &rules, report);
    let table = Table { layers: &layers, rules: &rules, library: true };
    let mut packages = Packages::default();
    if let Some(s) = drawing.child("schematic") {
        packages.add(s, &table, report);
    }
    let board = Board {
        layers: layers.defs(report),
        nets: vec![String::new()],
        templates: packages.footprints().cloned().collect(),
        ..Board::default()
    };
    (board, packages)
}

/// The symbol of each element of a board.
fn places(s: &Schematic, elements: &[String]) -> Vec<Option<Place>> {
    let mut known: HashMap<&str, Place> = HashMap::new();
    let uses = s.uses();
    for (i, u) in uses.iter().enumerate() {
        for (at, p) in s.pages[u.page].parts.iter().enumerate() {
            if s.symbols[p.symbol].power == Power::No {
                known.entry(s.reference(p, &u.path)).or_insert((i, at));
            }
        }
    }
    elements.iter().map(|e| known.get(e.as_str()).copied()).collect()
}

fn add_board(out: &mut Import, mut c: Converted, variables: &mut BTreeMap<String, String>) {
    for name in c.board.repair_courtyards() {
        let text = "Lines in courtyards that enclose nothing moved to the fabrication layer";
        c.report.item(Level::Info, text, name);
    }
    let edge = c.board.repair_edge();
    let mut tell = |yes: bool, level, text: &str| {
        if yes {
            c.report.add(level, text);
        }
    };
    let text = "Slots that were drawn as wide lines are now cut-outs with their outline";
    tell(edge.slots > 0, Level::Changed, text);
    let text = "Lines on the board's edge that enclose nothing moved to the layer for drawings";
    tell(edge.loose > 0, Level::Changed, text);
    let text = "The board has no closed outline. Draw one on the layer Edge.Cuts";
    tell(edge.open, Level::Lost, text);
    c.board.allow_mask_bridges();
    c.board.center_on_page();
    out.rules = demands::rules(&c);
    for (name, value) in std::mem::take(&mut c.values) {
        let known = variables.entry(name).or_default();
        if known.is_empty() {
            *known = value;
        }
    }
    let text = "Eagle does not check the silkscreen, so the checks of it are off. They can be turned on in the board setup";
    c.report.add(Level::Info, text);
    for kind in ["silk_over_copper", "silk_overlap", "silk_edge_clearance"] {
        out.severities.push((kind.to_owned(), Severity::Ignore));
    }
    if c.board.zones.iter().any(|z| z.islands == Islands::Keep) {
        // Copper without a connection is wanted there.
        out.severities.push(("isolated_copper".to_owned(), Severity::Ignore));
    }
    out.board = Some(c.board);
    out.report.append(c.report);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::{Geometry, pt};
    use ecad_import::board::Layer;

    const BOARD: &str = r#"<?xml version="1.0"?><eagle version="9.6.2"><drawing><layers>
        <layer number="1" name="Top"/><layer number="16" name="Bottom"/><layer number="20" name="Dimension"/>
        <layer number="21" name="tPlace"/><layer number="22" name="bPlace"/></layers>
        <board><plain>
        <wire x1="0" y1="0" x2="40" y2="0" width="0" layer="20"/>
        <wire x1="40" y1="0" x2="40" y2="20" width="0" layer="20"/>
        <wire x1="40" y1="20" x2="0" y2="20" width="0" layer="20" curve="90"/>
        <wire x1="0" y1="20" x2="0" y2="0" width="0" layer="20"/>
        <wire x1="30" y1="5" x2="35" y2="5" width="1" layer="20"/></plain>
        <libraries><library name="Own"><packages><package name="R">
        <smd name="1" x="-1" y="0" dx="1" dy="2" layer="1"/><smd name="2" x="1" y="0" dx="1" dy="2" layer="1"/>
        <wire x1="1" y1="0" x2="4" y2="0" width="0.3" layer="1"/>
        <wire x1="-1" y1="1.5" x2="1" y2="1.5" width="0.2" layer="21"/>
        <text x="0" y="2" size="1" layer="25">&gt;NAME</text></package></packages></library></libraries>
        <elements><element name="R1" library="Own" package="R" value="1k" x="10" y="10" rot="R90"/>
        <element name="R2" library="Own" package="R" value="2k" x="20" y="10" rot="MR0"/></elements>
        <signals><signal name="!RESET"><contactref element="R1" pad="1"/><contactref element="R2" pad="2"/>
        <wire x1="10" y1="9" x2="15" y2="4" width="0.25" layer="1"/>
        <via x="15" y="4" extent="1-16" drill="0.4"/>
        <wire x1="15" y1="4" x2="19" y2="10" width="0" layer="19"/></signal></signals>
        </board></drawing></eagle>"#;

    #[test]
    fn a_board() {
        let i = import("a", BOARD.as_bytes(), &|_| None).unwrap();
        let b = i.board.unwrap();
        let [r1, r2] = b.footprints.as_slice() else { panic!() };
        let net = b.nets.iter().position(|n| n == "~{RESET}").unwrap();
        let nets = |f: &ecad_import::board::Footprint| -> Vec<_> {
            f.pads.iter().map(|p| (p.number.clone(), p.net == net)).collect()
        };
        let list = |a, b, c| [("1", a), ("2", b), ("2", c)].map(|(n, y)| (n.to_owned(), y));
        // The line at pad 2 is a part of it.
        assert_eq!(nets(r1), list(true, false, false));
        assert_eq!(nets(r2), list(false, true, true));
        // Up on the page is where y gets smaller.
        assert_eq!(r2.position - r1.position, pt(10_000_000, 0));
        assert!(r2.back && r2.pads[1].layers.contains(Layer::B_CU));
        let at = |f: &ecad_import::board::Footprint, i: usize| f.pads[i].position.rotated(f.angle);
        assert_eq!((at(r1, 0), at(r2, 1)), (pt(0, 1_000_000), pt(-1_000_000, 0)));
        let (from, to) = (b.tracks[0].start, b.tracks[0].end);
        assert_eq!((from, to - from), (r1.position + at(r1, 0), pt(5_000_000, 5_000_000)));
        assert_eq!((b.tracks.len(), b.vias.len(), b.vias[0].position), (1, 1, to));
        // The wide line on the edge is a slot, and the airwire is told.
        let edge: Vec<&Geometry> = b
            .drawings
            .iter()
            .filter(|d| d.layers.contains(Layer::EDGE))
            .map(|d| &d.geometry)
            .collect();
        assert!(matches!(edge.as_slice(), [.., Geometry::Polygon(_)]) && edge.len() == 5);
        let notes = i.report.to_string();
        assert!(notes.contains("not completely routed") && notes.contains("Slots"), "{notes}");
        assert!(!notes.contains("Missing"), "{notes}");
    }

    #[test]
    fn other_files() {
        for data in ["", "<eagle", "<eagle></eagle>", "<a><eagle/></a>", "(kicad_pcb)"] {
            assert!(import("a", data.as_bytes(), &|_| None).is_none(), "{data}");
        }
        // Damaged ones give what is left.
        let some = import("a", &BOARD.as_bytes()[..1500], &|_| None).unwrap();
        assert!(some.report.to_string().contains("end of the file is missing"));
    }
}
