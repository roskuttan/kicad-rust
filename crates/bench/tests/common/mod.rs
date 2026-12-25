//! Boards written down in short.

use ecad_board::Board;

pub type Pads<'a> = &'a [(&'a str, &'a str, &'a str, &'a str)];

pub fn part(lib: &str, name: &str, value: &str, pads: Pads) -> String {
    let pads: String = pads.iter().zip(0..).map(|((number, net, function, kind), x)| format!(
        r#"(pad "{number}" smd rect (at {x} 0) (size 0.5 0.5) (layers "F.Cu") (net "{net}") (pinfunction "{function}") (pintype "{kind}"))"#
    )).collect();
    format!(
        r#"(footprint "{lib}" (layer "F.Cu") (at 10 10) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
        (property "Value" "{value}" (at 0 0) (layer "F.Fab")) {pads})"#
    )
}

#[allow(dead_code)]
pub fn two(lib: &str, name: &str, value: &str, a: &str, b: &str) -> String {
    part(lib, name, value, &[("1", a, "1", "passive"), ("2", b, "2", "passive")])
}

pub fn board(parts: &[String]) -> Board {
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) {})"#,
        parts.concat()
    );
    Board::parse(text).unwrap()
}
