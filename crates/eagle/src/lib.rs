//! Reads designs of Eagle: the files of its version 6 and newer, which are XML, and older ones.

mod binary;
mod board;
mod demands;
mod draw;
mod layers;
mod package;
mod rules;
mod values;
mod xml;

use ecad_import::board::Islands;
use ecad_import::{Import, Level, Severity};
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

/// A board. `None` if the file is not one.
pub fn import_board(name: &str, data: &[u8]) -> Option<Import> {
    let mut c = board::convert(&drawing(data)?)?;
    let mut out = Import { name: name.to_owned(), source: PROGRAM.to_owned(), ..Import::default() };
    for name in c.board.repair_courtyards() {
        let text = "Lines in courtyards that enclose nothing moved to the fabrication layer";
        c.report.item(Level::Info, text, name);
    }
    if is_cut_off(data) {
        c.report
            .add(Level::Lost, "The end of the file is missing, and with it a part of the design");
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
    for (name, value) in &c.values {
        if value.is_empty() {
            let text = "Texts on the board name values it does not have. They can be set in the project's text variables";
            c.report.item(Level::Changed, text, name.as_str());
        }
        let value = if value.is_empty() { format!(">{name}") } else { value.clone() };
        out.variables.push((name.clone(), value));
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
    out.report = c.report;
    Some(out)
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
        let i = import_board("a", BOARD.as_bytes()).unwrap();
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
            assert!(import_board("a", data.as_bytes()).is_none(), "{data}");
        }
        // Damaged ones give what is left.
        let some = import_board("a", &BOARD.as_bytes()[..1500]).unwrap();
        assert!(some.report.to_string().contains("end of the file is missing"));
    }
}
