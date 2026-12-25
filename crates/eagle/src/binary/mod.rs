//! Files from before version 6, which are not XML. They become what they would be there, so all
//! else is the same for both.

mod blocks;
mod convert;
mod rules;
mod sheets;

pub use blocks::kind::DRAWING as START;
pub use convert::Names;

use crate::xml::Node;

/// Reads a file. Gives the `drawing` in it.
pub fn read(data: &[u8]) -> Option<Node> {
    let (drawing, rest) = blocks::read(data)?;
    Some(convert::drawing(&drawing, rest))
}

#[cfg(test)]
mod tests {
    use super::blocks::kind::*;
    use super::*;

    /// A block with some of its bytes, each list from a place on.
    fn block(kind: u8, parts: &[(usize, &[u8])]) -> Vec<u8> {
        let mut b = vec![0; blocks::SIZE];
        b[0] = kind;
        for (at, bytes) in parts {
            b[*at..*at + bytes.len()].copy_from_slice(bytes);
        }
        b
    }

    /// Two lengths in tenths of a micrometre.
    fn two(x: i32, y: i32) -> [u8; 8] {
        let mut out = [0; 8];
        out[..4].copy_from_slice(&x.to_le_bytes());
        out[4..].copy_from_slice(&y.to_le_bytes());
        out
    }

    #[test]
    fn a_board() {
        let inside = [
            block(LAYER, &[(3, &[1]), (15, b"Top")]),
            // One library, a line, one element, and a signal with two in it.
            block(BOARD, &[(2, &[1, 0]), (12, &[4]), (16, &[2]), (20, &[3])]),
            block(PACKAGES, &[(4, &[3]), (16, b"Own")]),
            block(PACKAGE, &[(2, &[2, 0]), (18, b"R")]),
            block(SMD, &[(3, &[1]), (4, &two(-10_000, 0)), (12, &[0x88, 0x13]), (19, b"1")]),
            // No solder mask opening.
            block(SMD, &[(3, &[1]), (4, &two(10_000, 0)), (18, &[1]), (19, b"2")]),
            block(WIRE, &[(3, &[20]), (4, &two(0, 0)), (12, &two(400_000, 0)), (20, &[100, 0])]),
            block(
                ELEMENT,
                &[(2, &[1, 0]), (4, &two(100_000, 50_000)), (12, &[1, 0, 1, 0]), (17, &[4])],
            ),
            block(ELEMENT_NAMES, &[(2, b"R1"), (10, b"\x7f")]),
            block(SIGNAL, &[(2, &[2, 0]), (16, b"GND")]),
            block(CONTACT_REF, &[(4, &[1, 0, 2, 0])]),
            block(VIA, &[(4, &two(5, 6)), (12, &[0xd0, 7]), (16, &[0xf0])]),
        ];
        let count = inside.len() as u8 + 1;
        let mut file = block(DRAWING, &[(4, &[count]), (8, &[5])]);
        inside.iter().for_each(|b| file.extend(b));
        file.extend([0x13, 0x12, 0x99, 0x19, 10, 0, 0, 0]);
        file.extend(b"4.7k 1%\0\0\0\x01\x02\x03\x04");

        let n = read(&file).unwrap();
        let board = n.child("board").unwrap();
        let e = board.list("elements", "element").next().unwrap();
        assert_eq!((e.str("name"), e.str("value")), ("R1", "4.7k 1%"));
        assert_eq!((e.str("x"), e.str("y"), e.str("rot")), ("10", "5", "R90"));
        assert_eq!((e.str("library"), e.str("package")), ("Own", "R"));
        let package = board.child("libraries").unwrap().children[0].list("packages", "package");
        let smds: Vec<_> = package.flat_map(|p| p.all("smd")).collect();
        assert_eq!((smds[0].str("x"), smds[0].str("dx")), ("-1", "1"));
        assert_eq!((smds[0].str("stop"), smds[1].str("stop")), ("yes", "no"));
        let signal = board.list("signals", "signal").next().unwrap();
        let contact = signal.child("contactref").unwrap();
        assert_eq!((contact.str("element"), contact.str("pad")), ("R1", "2"));
        let via = signal.child("via").unwrap();
        assert_eq!((via.str("extent"), via.str("drill")), ("1-16", "0.4"));
        let wire = board.list("plain", "wire").next().unwrap();
        assert_eq!((wire.str("x2"), wire.str("width"), wire.str("layer")), ("40", "0.02", "20"));

        damaged(&file);
        assert!(read(b"<?xml version=\"1.0\"?>").is_none());
    }

    /// What is cut off or damaged is no reason to stop.
    fn damaged(file: &[u8]) {
        for end in 0..file.len() {
            read(&file[..end]);
        }
    }

    #[test]
    fn a_schematic() {
        let part = |name: &[u8]| {
            block(PART, &[(2, &[1, 0]), (4, &[1, 0, 1, 0, 1]), (11, name), (16, b"4k7")])
        };
        let inside = [
            block(LAYER, &[(2, &[15, 91]), (15, b"Nets")]),
            // 14 blocks of libraries, then a sheet with 9 in it.
            block(SCHEMA, &[(4, &[14]), (8, &[10])]),
            block(LIBRARY, &[(4, &[5]), (8, &[4]), (12, &[4])]),
            block(DEVICES, &[(4, &[1]), (16, b"Own")]),
            // The pins take two bits of the numbers, which have one byte.
            block(DEVICE, &[(2, &[1, 0, 2, 0]), (7, &[0x82]), (8, b"R"), (18, b"R-EU")]),
            block(VARIANT, &[(2, &[1, 0]), (4, &[1, 0]), (19, b"''")]),
            block(CONNECTIONS, &[(2, &[4 | 2, 4 | 1])]),
            block(GATE, &[(12, &[2, 0, 1, 0]), (16, b"A")]),
            block(SYMBOLS, &[(4, &[3]), (16, b"Own")]),
            block(SYMBOL, &[(2, &[2, 0]), (16, b"R")]),
            block(PIN, &[(4, &two(-50_800, 0)), (12, &[0x16]), (14, b"L")]),
            block(PIN, &[(4, &two(50_800, 0)), (12, &[0x96]), (14, b"H")]),
            block(PACKAGES, &[(4, &[3]), (16, b"Own")]),
            block(PACKAGE, &[(2, &[2, 0]), (18, b"0603")]),
            block(SMD, &[(3, &[1]), (4, &two(-10_000, 0)), (19, b"1")]),
            block(SMD, &[(3, &[1]), (4, &two(10_000, 0)), (19, b"2")]),
            block(SHEET, &[(12, &[4]), (16, &[0]), (20, &[5])]),
            part(b"R1"),
            block(INSTANCE, &[(14, &[1, 0])]),
            part(b"R2"),
            // Turned by 180 degrees.
            block(INSTANCE, &[(4, &two(254_000, 0)), (14, &[1, 0, 0, 8])]),
            block(NET, &[(2, &[4, 0]), (16, b"OUT")]),
            block(PATH, &[(2, &[3, 0])]),
            block(PIN_REF, &[(4, &[1, 0, 1, 0, 2])]),
            block(PIN_REF, &[(4, &[2, 0, 1, 0, 2])]),
            block(WIRE, &[(3, &[91]), (4, &two(50_800, 0)), (12, &two(203_200, 0))]),
        ];
        let count = inside.len() as u8 + 1;
        let mut file = block(DRAWING, &[(4, &[count]), (8, &[5])]);
        inside.iter().for_each(|b| file.extend(b));
        file.extend([0x13, 0x12, 0x99, 0x19, 0, 0, 0, 0]);

        let import = crate::import("a", &file, &|_| None).unwrap();
        let notes = import.report.to_string();
        assert!(notes.contains("all 1 nets") && notes.contains("same 2 pins"), "{notes}");
        assert!(!notes.contains("Missing"), "{notes}");
        let page = &import.schematic.as_ref().unwrap().pages[0];
        let values = page.parts.iter().map(|p| (p.field("Value"), p.field("Footprint")));
        assert_eq!(values.collect::<Vec<_>>(), [("4k7", "Own:0603"); 2]);
        // Pad 1 is at the second pin.
        let circuit = import.circuit().unwrap();
        let on_net = circuit.components[0].terminals.iter().find(|t| t.net == "/OUT");
        assert_eq!(on_net.map(|t| t.number.as_str()), Some("1"));
        damaged(&file);
    }
}
